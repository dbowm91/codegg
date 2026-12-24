# Provider Module Architecture

## Purpose

The provider crate (`crates/codegg-providers/`) is the unified LLM backend
abstraction layer. It defines the `Provider` trait, implements 15+ provider
backends, manages credential resolution through a single resolver path,
and provides resilience primitives (circuit breaker, fallback, response
cache).

**Re-export**: `codegg::provider` via `pub use codegg_providers as provider`
in `src/lib.rs` (`src/lib.rs:16`).

**Not everything in the crate is reachable.** The crate also carries
compiled-in capability that no registration path or caller selects: the
`ProviderCache` in `cache.rs`, the `vertex.rs` / `copilot.rs` /
`cloudflare.rs` / `gitlab.rs` provider modules, and the
`create_sap_ai_core` / `create_zenmux` / `create_kilo` /
`create_vercel_ai_gateway` factories. The reachable set is the 17 ids in
`builtin_registration_order()` plus the `eggpool` / `custom` / `azure`
durable-connection entries and the `chatgpt_oauth` / `xai_oauth` OAuth setup
entries.

## Where It Lives

| Path | Role |
|------|------|
| `crates/codegg-providers/src/provider_core.rs` | Trait, registry, types, registration |
| `crates/codegg-providers/src/anthropic.rs` | Anthropic Messages API |
| `crates/codegg-providers/src/openai.rs` | OpenAI Chat Completions |
| `crates/codegg-providers/src/google.rs` | Google Generative Language API |
| `crates/codegg-providers/src/azure.rs` | Azure OpenAI Service |
| `crates/codegg-providers/src/vertex.rs` | Google Vertex AI (wraps OpenAI-compat) — **not wired** |
| `crates/codegg-providers/src/bedrock.rs` | AWS Bedrock with SigV4 signing |
| `crates/codegg-providers/src/openrouter.rs` | OpenRouter aggregator |
| `crates/codegg-providers/src/openai_compatible.rs` | Generic OpenAI-compatible |
| `crates/codegg-providers/src/copilot.rs` | GitHub Copilot — **not wired** |
| `crates/codegg-providers/src/cloudflare.rs` | Cloudflare Workers AI — **not wired** |
| `crates/codegg-providers/src/gitlab.rs` | GitLab AI gateway — **not wired** |
| `crates/codegg-providers/src/opencode_zen.rs` | OpenCode Zen service |
| `crates/codegg-providers/src/opencode_go.rs` | OpenCode Go multi-surface provider (M011) |
| `crates/codegg-providers/src/provider_profile.rs` | Pure projection of the shared provider profile (surface routes, wire resolution) |
| `crates/codegg-providers/src/setup_catalog.rs` | Pre-credential provider-definition authority (C002) |
| `crates/codegg-providers/src/oauth.rs` | Embedded Eggpass OAuth provider bindings, profiles and shared token cache |
| `crates/codegg-providers/src/chatgpt.rs` | ChatGPT Responses-only adapter (wraps `eggpass-provider`) |
| `crates/codegg-providers/src/qualification.rs` | Catalog-vs-credential qualification types (M010) |
| `crates/codegg-providers/src/eggpool.rs` | Bounded compatible `/models` probe core and reason codes |
| `crates/codegg-providers/src/connection.rs` | Durable connection secret references and rotation guards |
| `crates/codegg-providers/src/additional.rs` | Factory functions for OpenAI-compat providers |
| `crates/codegg-providers/src/wire.rs` | Canonical bridge, shared family codecs, stream decoding, and completed tool-call accumulation |
| `crates/codegg-providers/src/fallback.rs` | FallbackProvider with circuit breaker |
| `crates/codegg-providers/src/circuit.rs` | CircuitBreaker implementation |
| `crates/codegg-providers/src/discovery.rs` | ModelDiscoveryService with SQLite cache |
| `crates/codegg-providers/src/text_tool_parser.rs` | Bounded textual tool-call repair |
| `crates/codegg-providers/src/cache.rs` | Provider response cache — **not wired** |
| `crates/codegg-providers/src/responses_api.rs` | OpenAI Responses API adapter |
| `crates/codegg-providers/src/auth_types.rs` | Credential, CredentialStore, AuthResolver |
| `crates/codegg-providers/src/crypto.rs` | AES-256-GCM / Argon2id primitives |
| `crates/codegg-providers/src/error.rs` | `ProviderError` taxonomy and retry disposition |
| `crates/codegg-providers/src/inline.rs` | Inline provider descriptor, header bounds, descriptor registration |
| `crates/codegg-providers/src/retry.rs` | Bounded retry chain contract (`RetryContext`, dispositions) |

## How It Works

### Registration Flow

Two entry points exist:

**`register_builtin(registry)`** (`provider_core.rs:632`) — registers 15
providers, each gated on its environment variable. No config dependency.

**`register_builtin_with_config(registry, config)`** (`provider_core.rs:1122`)
— the primary production path. Registers 17 providers by checking config
first, then falling back to env vars per-provider. Uses three helper
functions with a single credential resolution path, each wired to an
explicit `CredentialCapability` from `credential_capability_for`
(`provider_core.rs:717`):

1. `register_config_provider` (`ApiKeyOnly`) — for providers with
   base_url override (anthropic, openai, google, openrouter)
2. `register_credential_provider` (`ApiKeyOrBearer`) — for
   OpenAI-compatible providers that accept a `Credential` envelope
   (mistral, groq, deepinfra, cerebras, cohere, together, perplexity,
   xai, venice, opencode_go, generalcompute)
3. `register_api_key_provider` (`ApiKeyOnly`) — for providers needing a
   static API key string only (opencode_zen, minimax)

The full matrix (including `builtin_registration_order()`) is the
executable contract; `capability_matrix_covers_every_registration_branch`
fails if a branch is unclassified. Unknown provider ids default to
`ApiKeyOnly`.

The setup catalog (`crates/codegg-providers/src/setup_catalog.rs`) is the
single source of truth behind that matrix: `credential_capability_for`
reports the catalog definition's capability, the fixed base-URL constants
are shared with the `additional` constructors, and
`catalog_covers_builtin_registration_order_with_explicit_disposition` fails
when a built-in lands without a setup disposition. `ProviderRegistry`
holds live instances only; the setup catalog describes providers before
credentials exist and drives `/connect` selection plus durable
provisioning.

Each definition carries `credential_required`. Hosted catalog entries
(`orcarouter`, `openscale`, `fireworks`, `neuralwatt`) pin a fixed endpoint
and require a credential; `ollama`, `lm_studio`, and `custom` set it to
`false`, so `/connect` admits a blank credential. An `OptionalOverride`
endpoint policy supplies the catalog's loopback default
(`OLLAMA_BASE_URL` or `LM_STUDIO_BASE_URL`) when the endpoint is left blank,
while `RequiredEndpoint` (`custom`) refuses a blank or malformed URL. A
credentialless durable connection is declared with `auth: none`, binds
without resolving or storing a credential, records `no_credential_required`
in provider health, and its OpenAI-compatible transport omits the
`Authorization` header. Rotation over an endpoint-only connection rewrites
the endpoint without storing a secret.

Both the turn pass and the process-wide pass share `register_builtins_with_store`.
After the builtin and OAuth branches, `register_durable_connection_pins` builds
each remaining pin that carries a `TurnConnectionRoute` through the single
canonical `build_durable_provider(provider_id, credential, base_url, display_name)`
and registers it under the pin's registration key (`KIND` or `KIND:NAME`). That
is how `openscale`, `orcarouter`, `fireworks`, `neuralwatt`, `ollama`,
`lm_studio`, `custom`, and `azure` connections reach a turn or a
`codegg providers` listing at all: they have no builtin registration branch.
When the bound record is absent, a missing credential is accepted only when
the setup definition declares `credential_required = false`, synthesising an
empty key (the request sends no `Authorization` header); a required empty
secret is refused, a disabled provider is skipped, a registration key already
filled by a builtin or OAuth branch is left untouched, and a build failure is
recorded under the registration key so the turn caller reports `Unresolved`.

If the registry is still empty after config-based registration, falls back
to `register_builtin()` for env-var-only registration. This means:
**adding any provider via config does NOT disable others**. Each provider
independently checks config then env var. Only when config-based
registration produces zero results does the pure env-var path run.

`disabled_providers` is checked per-provider in each helper and matching
providers are skipped. `enabled_providers`, when present, is an allowlist over
provider ids: every catalog, built-in, OAuth and durable-connection provider id
not listed is skipped, and an id in both lists stays disabled (deny wins). An
absent allowlist leaves only `disabled_providers` in force.

**Legacy `provider/model` ambiguity** (`session/legacy_resolution.rs`).
Ambiguity is decided **only among connections the caller could actually
select** (`ProviderConnectionState::Active`). Tombstoned, disabled,
credential-missing, errored, and stale rows are not selectable, so they must
not make a healthy provider look ambiguous. This matters because the `/connect`
replacement path retires the superseded row in place rather than deleting it
(`state = 'disabled'` projection + authoritative `tombstoned` in
`provider_connection_lifecycle` + a tombstone row), so every provider that had a
connection replaced would otherwise become permanently unresolvable through the
legacy string. With no selectable row, the first matching row is still classified
so the caller gets an actionable state instead of a silent pick.

### Inline Provider Descriptor (E001)

An embedding host may supply one provider connection per session instead of a
config file or a credential-store entry. The wire type is
`InlineProviderDescriptor` (`crates/codegg-providers/src/inline.rs`); it is
serialized in camelCase and is never persisted.

```json
{
  "id": "eggui",
  "displayName": "EggUI",
  "baseUrl": "https://opencode.ai/inference/go/openai/v1/",
  "protocol": "chat_completions",
  "headers": [{"name": "x-opencode-session", "value": "…"}],
  "credential": {"kind": "api_key", "value": "…"},
  "models": [{"id": "deepseek-v4.1-flash", "contextWindow": 128000,
              "maxOutputTokens": 8192, "supportsTools": true}]
}
```

`register_inline_provider(registry, &descriptor)` validates, resolves the
credential, builds an `OpenAiCompatibleProvider`, and registers it under
`descriptor.id`. It consults no `Config`, no credential store, and no reviewed
wire mapping. `protocol` is an allow-list of one (`chat_completions`), so an
undeclared surface is refused rather than guessed; a model id outside every
built-in list is valid on this provider. Empty `models` is legal and leaves the
ordinary resolver in charge.

Bounds and refusal reasons are typed by `InlineProviderError`, one variant per
rejection, naming the field. `id` is 1–64 characters of `[a-z0-9._-]`;
`displayName` ≤ 64; `baseUrl` is an absolute `http`/`https` URL with no
userinfo, query, fragment, or traversal segment; `headers` is at most 16
`{name, value}` pairs and 8 KiB total, with valid HTTP names, no duplicates, no
CR/LF, and `authorization`, `proxy-authorization`, `content-type` and
`user-agent` reserved; `models` is at most 64 entries.

`OpenAiCompatibleProvider` holds a bounded declared-header list rather than the
single session-affinity name it used to. `with_session_affinity_header` pushes
one dynamic entry, `with_provider_headers(ProviderHeaders)` pushes static
entries, and every declared header is written to the request verbatim. A
duplicate or transport-owned name is refused when the provider is built, before
any network I/O.

Descriptor model metadata reaches the loop through its existing
`ModelProfileResolver` seam: `InlineModelProfile::apply_to_config` installs the
declared `contextWindow` and `maxOutputTokens` into the per-session `Config`
(`model_profile` plus the compaction bounds the execution policy reads first).
Fields that are absent are not installed, so the built-in resolver's value
stands. There is no process-global profile.

`ProviderErrorClass` (`crates/codegg-providers/src/error.rs`) is the typed
failure taxonomy (`auth`, `model_not_found`, `model_not_supported`,
`context_length`, `rate_limit`, `invalid_request`, `transport`, `protocol`,
`upstream`), reachable as `ProviderError::class()`. It uses the upstream status
and transport kind where known and leaves every existing message and code
unchanged.

**Secrets.** The credential is resolved only inside
`register_inline_provider`; the `env` form reads its variable there and retains
only the value in the live `Credential`. `Debug` for the descriptor and the
credential prints `<redacted>`, and `redacted_json()` redacts both the
credential and every header value (header values are treated as secrets by the
host contract). Validation errors name fields and indexes, never values. A
descriptor is never written to disk and never merged into configuration.

### Credential Resolution

`resolve_provider_credential(provider_id, cfg, env_var, store, pins)`
(`provider_core.rs:759`) is the single resolution path. It builds a
`ResolverContext` with `capability = credential_capability_for(provider_id)`
and calls `AuthResolver::resolve`. Stored bearer records resolve only for
`ApiKeyOrBearer` or `BearerOnly` targets; for `ApiKeyOnly` targets they
return typed `AuthError::Unsupported` (never a silent miss or an API-key
reinterpretation). Static API keys are refused for `BearerOnly` OAuth setup
entries. Expired static records return `AuthError::Expired` before transport;
refreshable OAuth records resolve and refresh through their `OAuthBinding`.
Resolution order:

0. **`pins` — the turn's connection binding** (a turn only; see below). This
   precedes every other source, including config and env.
1. Explicit `auth.env` env var
2. Conventional `{PROVIDER}_API_KEY`
3. Inline `auth.value`
4. Decrypted `auth.encrypted_value` (requires a resolvable master key: an explicit environment key or the existing CodeGG-managed key)

Steps 1–4 are the typed `auth` arm. When none of them hits, the resolver
**falls through** to the shared no-auth tail, so the effective order of the
remaining sources is:

5. `ctx.env_override` (test-only) → `EnvExplicit`
6. Conventional `{PROVIDER}_API_KEY` → `EnvConventional`
7. Legacy `api_key` → `LegacyApiKey`
8. Decrypted legacy `encrypted_api_key` → `LegacyDecrypted`
9. User-level `CredentialStore` lookup by `account_id` → `UserStore`

The legacy fields therefore precede the store, and the store's lookup
inside the resolver is an **exact-match** `find_record`, not a scan.

**Store fallback (all nine miss).** When the resolver returns `None`,
`resolve_provider_credential` makes one final attempt against the
`CredentialStore` by provider id. This is a **second, different** store
lookup: it *counts* usable records instead of racing them — expired records
are not candidates, one usable record resolves, and two or more return typed
`AuthError::AmbiguousCredential` naming every candidate account. It exists
because a credential added through the TUI `/connect` flow is written *only*
to the credential store: it appears in neither config nor the environment.
Without the fallback such a provider resolved to `None`, was skipped at
registration (`NO KEY for provider ...`), and contributed no models — so
`/connect` reported success while `/models` stayed empty. The fallback never
displaces the precedence above: config and env still win whenever they
resolve.
Covered by `resolve_provider_credential_falls_back_to_store_without_config_entry`
and `env_still_wins_over_the_store_fallback` in `provider_core.rs`.

**The store is unsorted, so "first match" is a coin flip.** `CredentialStore::list`
returns the on-disk vector in insertion order. A provider that has been rotated
holds the superseded `rot-<uuid>` record beside the live one, so a first-match
pick authenticates with the key the user replaced — the rotation appears to do
nothing. Refusing the ambiguous case is what makes the store a safe source; a
`no-account` label in a candidate list means a legacy account-less record.

**A credential provider is registered only when a credential resolves for it.**
`register_credential_provider` adds a provider through the resolver above, so a
provider whose credential does not resolve is not in the registry at all. A
turn that names such a provider is refused with `provider_not_found` *before*
it reaches the behaviour its own name describes, and that refusal says nothing
about the behaviour. A test that names one must therefore supply the key
itself — the way `MINIMAX_API_KEY` supplies the `minimax` provider's — rather
than inherit one from the operator's shell: a test whose pass or fail depends
on the ambient environment is not a test. The same rule holds for the durable
connection a test seeds: a connection row and its catalog rows make the
provider *selectable*, but the registry still needs the credential the
resolver can find.

### Turn Credential Authority (connection binding)

A turn bound to a durable connection authenticates with *that connection's*
account. This is the rule the store fallback cannot express, so it is threaded
explicitly:

- `daemon_turns.rs` reads the selected connection's `secret_binding` and hands
  the turn a `TurnCredentialLocator { provider_ref, account_ref, connection }`
  through `TurnRunInput::credential_locator`. The optional `connection` is a
  `TurnConnectionRoute { provider_id, display_name, base_url }` populated from
  the connection row (by `session_selection::connection_credential_locator`) so
  the registration pass can construct catalog-only and optional-credential
  providers through the one canonical `build_durable_provider`. The durable
  pin's own locator wins over the fallback chain; a session with no durable
  selection falls back to `unbound_turn_credential_locator`. Plaintext never
  crosses this boundary: the locator is a store address plus non-secret route
  metadata, and the credential is resolved inside the turn's own registration
  pass.
- **An unbound session still has connection authority.** Having no durable
  *model* selection is not the same as having no connection: the user connected
  the provider, and that connection names the exact account the turn must use.
  `unbound_turn_credential_locator` finds it — only `Active` connections, only
  those whose `ProviderKind::as_str` equals the turn's registry `provider_id`
  (so `other:opencode_go` matches the `opencode_go` registry entry), and only
  when **exactly one** qualifies and it carries a secret binding. Two active
  connections for one provider is a genuine ambiguity and returns `None`,
  leaving the refusal below in place rather than picking a winner. **A pinned
  session does not go through this rule**: its own pin already chose one row,
  and the turn reads that row directly.
  Without this, a rotation left the live record beside the orphan it replaced,
  the store count reached two, and *every* turn for that provider died with
  `provider_credential_ambiguous` while the connection holding the working key
  sat `active` in the database.
- **Process-wide paths carry the same authority.** `codegg exec`, `codegg
  models`, `/models`, and the model pickers have no session and no turn, so they
  used to fall straight through to the store fallback and refused any provider
  with more than one stored record — which is exactly what a rotation leaves
  behind. `connection_credential_locators` applies the identical rule to every
  provider at once (same `Active`-only, exactly-one, secret-binding-required
  exclusions) and `register_builtin_with_config_connections` pins them all, so
  those surfaces resolve the same provider set a turn does. The turn-scoped
  `register_builtin_with_config_for_turn` binds one provider because a turn names
  one; both share `TurnCredentialPin` and the same before-config/env/store
  ordering. When no locator can be read the call degrades to the pre-existing
  unbound order rather than registering nothing.
- The turn calls `register_builtin_with_config_for_turn(registry, config,
  provider_id, locator, store)`, which reads the bound record by **exact**
  `(provider_ref, account_ref)`, pins it for that provider's registration, and
  returns `ResolvedAuthSource::ConnectionBinding`. The pin is checked before
  config, env, and the store because rotation exists precisely so a connection's
  key changes while config, env, and other records still hold the old one.
- `provider_id` is the registry id the turn actually calls. For a session with
  a durable connection pin it comes from **the pinned row itself** — the same
  row that supplies the locator — so the provider id and the account can never
  disagree. It is never re-resolved from the client-supplied model string:
  re-resolving by provider kind is ambiguous as soon as a second connection of
  one kind is active, and the `ambiguous_provider` refusal it produced stopped
  every turn for a session that had already chosen its connection. The locator
  is still read from the *store* by `secret_provider_ref`, so a storage-key
  namespace (`other:opencode_go`) and a registry id never have to agree.
- **The client string is still checked, and only for existence.** The pin answers
  *which* connection; the client-supplied model string still has to name a provider
  the system knows, so a provider that names nothing keeps its own `unknown_provider`
  code instead of collapsing into `provider_not_found`. An *ambiguous* kind is not a
  refusal — the pin already chose — so `resolve_turn_provider`'s `AmbiguousProvider`
  is the one outcome the pinned path tolerates. Every other outcome (an empty model, a
  provider without a model, a connection that is not selectable) keeps its own code and
  refuses the turn before it runs.
- A bound-but-missing record is a hard failure
  (`TurnCredentialError::Missing`, code `connection_credential_missing`), never
  a fallback to another record for the same provider. The same holds for a bound
  credential that cannot build the provider at all.
- With no binding, several usable records for the turn's provider are
  `TurnCredentialError::Ambiguous` (code `provider_credential_ambiguous`) and the
  provider is *not* registered. A single record is unchanged. Resolution
  failures surface as `AppError::Provider(ProviderError::Auth(..))`, so HTTP
  surfaces report `401` rather than a transport error.

`register_builtin_with_config` remains the non-turn entry point (model
listing, pickers, work orders): it logs and skips a provider it cannot
resolve. It never picks between competing store records — that choice now
returns a typed error the caller may surface.

### Delegated runs inherit the parent's provider authority

A subagent is not a new user decision — it is the parent turn's own
continuation, so it resolves its provider **exactly** as `turn_runtime.rs` does.
`execute_agent_task` used to do neither of the two things that path does, and
every delegated run failed before it produced a token:

- It read the provider out of the ambient `Arc<ProviderRegistry>` captured when
  `SubAgentPool` was built. That registry has no connection authority, so a
  provider holding several stored accounts resolves as permanently
  `AmbiguousCredential` there — and it can never be otherwise, because the
  registry is built once, long before any session selects a connection.
- It sent `profile.resolved_model` — the **prefixed** `<provider>/<model>`
  string — as `ChatRequest.model`. Providers match their wire mapping by exact
  model id (`opencode_go::resolve` → `provider_profile::resolve_route`), so a
  child asking for `opencode_go/longcat-2.5-preview-free` failed closed with
  `has no reviewed wire mapping` while the parent, sending
  `longcat-2.5-preview-free` through the very same connection, succeeded.

Both are now shared with the main loop rather than reimplemented:

- `runtime_model_provider_segment` owns the provider half. A bare model id
  (`gpt-4o`) yields an **empty** provider segment, which is reported as unknown
  — the old hand-rolled `split('/').next()…unwrap_or("openai")` turned it into a
  provider name and died with `Provider 'gpt-4o' not found`. The storage-key
  form `other:opencode_go` is normalised here too.
- `model_name` (the bare id) is what reaches `ChatRequest`, `resolve_adapter`,
  and `ModelProfileResolver`.
- `session_connection_credential_locator` reads the **originating session's**
  durable connection and returns its `TurnCredentialLocator`, and the child
  registers through `register_builtin_with_config_for_turn` exactly as the turn
  does. The originating session (`agent_task.originating_session_id`) is used
  because it stays stable across nesting depth, so a grandchild inherits the
  root user's connection rather than the child session's empty one. It is
  best-effort: every failure degrades to `None`, which leaves the child on the
  same ambiguity-checked store fallback an unbound parent turn gets.
- The ambient registry is retained only as a **fallback** for a provider the
  turn-scoped pass does not build (a plugin-registered one, say), so nothing
  that worked before stops working.

`ExternalCommand` and the config-declared `OAuthDevice` auth modes are parsed
but return `AuthError::Unsupported`. The previous `std::process::Command`
shell-out path has been removed. Provider OAuth connections are separate
setup-catalog entries driven by the daemon-owned flow service; they never
resolve through `AuthConfig::OAuthDevice` (see *Embedded OAuth Provider
Connections (Eggpass)* below).

### Provider Lifecycle (Connection M4)

Durable connections use states: `active`, `disabled`,
`credential_missing`, `provisioning_rotating`, `tombstoned`, `error`,
`stale`. Only `active` is selectable. Delete removes the row outright; a
tombstone survives only while references still block removal, and purge
finishes it once they clear.

Rotation stages a new credential binding, validates the endpoint, runs
the bounded compatible model probe, and commits metadata in one SQLite
transaction. Connection refresh is explicit, single-flight, and bounded
by provider probe limits.

**Superseded-credential pruning (`prune_superseded_credential`).** A credential
rotation writes a fresh `rot-<uuid>` account and, for credential-bearing
rotations (`delete_previous_on_commit`, set by `ConnectionRotateBegin` for
`CredentialOnly` / `CredentialAndEndpoint`), drops the connection's previous
record so a rotation never accumulates an orphan. Replacement (`replace:
superseded`) prunes the same way. The rule is deliberately narrow:

- **Removed:** the *previous* binding of the connection being rotated or
  replaced, and only when it is provably unreferenced — no other
  `provider_connections` row carries the same
  `(secret_provider_ref, secret_account_ref)`. The account the just-committed
  write claimed is never a candidate.
- **Kept, and reported:** a superseded record another connection still binds.
  Deleting it would silently break that connection, so the prune is skipped
  with a warning naming the account. An unreadable connection store counts as
  "still referenced" — a failed read must never authorize a deletion.
- **Never swept:** records that no rotation produced. A key added by hand, or an
  orphan from an older build, is not attributable to any rotation, so nothing
  here deletes it. Those records surface through the ambiguity error above,
  which is what makes them visible and actionable.

Covered by `rotation_commits_new_revision_and_removes_only_previous_credential`
and `rotation_never_prunes_a_credential_another_connection_still_binds` in
`src/core/eggpool.rs`.

**`provider_connection_lifecycle` wins on read, and that is deliberate.**
`ProviderConnectionStore::apply_lifecycle_state` overwrites
`provider_connections.state` with the lifecycle row whenever one exists, so
`state` in the legacy table is a compatibility projection rather than the
source of truth. `transition()` keeps both in step inside a single
transaction (upsert for extended states, `DELETE` for `active`/`disabled`),
so the store's own write path is consistent and needs no change.

The sharp edge is *out-of-band* repair: a hand-run `UPDATE ... SET state` on
`provider_connections` alone is silently a no-op on read. Anything repairing
state directly against SQLite must write both tables — or, better, go through
the store's transition path. The `provider_connections.state` CHECK only
admits `active`/`disabled`/`credential_missing`, which is also why tombstoned
and superseded rows are recorded in the lifecycle table instead.

### Config-Declared Connection Materialization (C004 WP-B)

`ProviderConnectionProvisioner::reconcile_once` reads declarations from the
global configuration layer and calls `ConnectionDeclaration::resolve` with
`ConfigLayerKind::Global` and `LOCAL_OWNER_PRINCIPAL_ID`. The layer-aware
resolution defaults an omitted personal scope only for global declarations;
project-layer declarations are not materialized by this path.

`declaration_input` maps the declared auth descriptor to provider auth and uses
`AuthResolver`, rather than a second environment/decryption path. Resolved
API-key credentials (`env`, inline `value`, or `encrypted_value`) are persisted
through `CredentialStore` during reconciliation under the connection id. A
non-empty resolved credential must be present in the store before the row gets a
`secret_binding` and `Active` state. Missing, empty, unsupported, or otherwise
unresolvable auth produces no binding and a redacted reason code; an enabled
connection becomes `CredentialMissing`, while `enabled: false` remains
`Disabled`. Reconcile compares the resolved credential with its stored record
and skips `CredentialStore::put` when unchanged.

When an existing config-materialized declaration changes to another account or
no longer resolves, reconciliation retracts the prior bound record before
updating the connection projection. Secrets are never logged. Removal of a
declaration and its row follows the separate removal path.

Covered by `declared_api_key_value_materializes_and_pins_its_credential`,
`declared_api_key_env_materializes_when_set`,
`declared_api_key_env_without_value_is_missing_and_unbound`,
`declared_api_key_encrypted_value_materializes_credential`,
`removing_declared_env_reference_retracts_bound_credential`, and
`unchanged_declared_credential_reconcile_does_not_write_store` in
`src/core/eggpool.rs`.

### The Two Stores and the One Write (C005)

A provider connection lives in two stores, and they are not the same kind of
thing.

| Store | Holds | Authority |
|---|---|---|
| the global configuration file | the definition: provider kind, display name, endpoint, TLS policy, scope, auth and enabled | authoritative (ADR-0084 D1) |
| `provider_connections` and its sibling tables | the projection of that definition, plus what is not configuration: health, discovered catalogs, in-flight references, the deletion journal and the audit trail | derived for the definition, authoritative for the rest |

**The definition columns have exactly one writer.** `apply_definition`
(`crates/codegg-core/src/provider_connections.rs`) is the only function in the
tree that inserts into `provider_connections` or updates it with a definition
column. The materializer calls it to project the file; the rotation calls it
to project the definition it just wrote to the file. The two legacy authors —
`create` and `update` — sit behind
`#[cfg(any(test, feature = "test-support"))]`, so a shipped build does not
compile their SQL at all, and the feature that turns them back on is enabled
only from the root package's dev-dependencies.
`scripts/check_provider_connection_definition_authority.py` proves the
property, and its `--self-test` proves it rejects a writer that lost its
gate.

**The rotation writes the file, then projects the row.** A rotation that
changed only the row would be undone by the next reconcile, which projects
the file's declaration back onto the row — and, when the credential had been
pruned, would take the binding with it. `rotate_transaction`
(`src/core/eggpool.rs`) therefore resolves the declaration it commits with
the same `ConnectionDeclaration::resolve` the file resolves, writes it
through the configuration write authority, and projects the row from it in
the same transaction. A declaration the file would refuse is a refusal, not a
write: the rotation reports `declaration_invalid` and leaves the row and the
file untouched. The ownership marker is written after the file write, for
the same reason the import writes it after — a marker without a declaration
would let the reconcile pass purge the row it was meant to describe.

Covered by `a_rotation_survives_the_next_reconcile` and
`a_rotation_refuses_a_display_name_the_file_would_not_carry` in
`src/core/eggpool.rs`.

### The Projection Revision and the Rotation Contract (C004 WP-B)

`materialize_declaration` (`crates/codegg-core/src/provider_connections.rs`)
separates a **definition change** from a **state change**. The revision tracks
the definition — provider kind, display name, endpoint, TLS policy, scope and
the secret binding — and a lifecycle transition alone does not move it. A
connection published by `/connect` is therefore revision 1: the create path
materializes it once while provisioning and once when it is published, and the
second materialization changes the lifecycle state only. Re-applying an
unchanged declaration is idempotent in the revision and in the row's models.

**A replaced connection is retired in place, not purged.** `finalize`
(`src/core/eggpool.rs`) retires the superseded row inside the transaction that
publishes the replacement: its legacy state becomes `disabled`, its lifecycle
row becomes `tombstoned`, a tombstone record is written, the audit trail keeps
`replace:superseded`, and the sessions pinned to it are repointed at the
replacement. The row stays. Its declaration leaves the file, because the file
is the authority for the definition and a rotation replaces one declaration
with another under a fresh connection id — the retired connection is not
re-declared. The provisioner's delete path stays the owner of an *explicit*
removal, and that is what purges a row.

**The audit trail tells a rotation from a removal.** `retired_by_replacement`
(`src/core/eggpool.rs`) reads `provider_connection_audit_events`: a connection
with a `replace:superseded` event and no `transition:tombstoned` event was
retired by a rotation, so the reconcile pass must not purge it; a connection
whose `transition:tombstoned` event is present was explicitly removed, and it
is purged. Without the discriminator, the removal path would delete the row a
rotation deliberately kept.

**Two stated limits.** `reconcile_once` reads the global layer only, so a
project-layer declaration is not materialized by that path. And the rotation's
declaration removal happens after the publishing transaction commits, so a
crash in that window leaves a declaration for a retired connection; reconcile
skips it — `materialize_declaration` answers `Conflict` for a tombstoned row —
rather than resurrecting it, and the stale declaration stays inert until the
file is edited. Reconcile does not edit the file: it runs on read paths, and an
automatic file rewrite is the silent escalation C001 exists to stop.

Covered by `successful_provision_persists_redacted_connection_and_catalog`,
`connection_replacement_repoints_only_sessions_pinned_to_the_retired_id` and
`reusing_a_name_replaces_that_connection` in `src/core/eggpool.rs`.

### The One-Time Import (C004 WP-C)

`ProviderConnectionProvisioner::import_declarations` (`src/core/eggpool.rs`)
migrates the connection rows that predate the configuration file into it,
once, on an operator's command. The surface is `codegg connections import
[--dry-run]`, which sends `CoreRequest::ProviderConnectionImport`
(`crates/codegg-protocol/src/core.rs`) and is served by the daemon
(`src/core/daemon_providers.rs`). The request is local-only — it rewrites the
owner's global configuration file — and its authorization descriptor is
`ScopeKind::Opaque` with `Capability::ProjectConfigure`, so a team principal
fails closed and only the local owner may run it. It is not a composer
command: a one-time maintenance operation does not belong in every session's
command list.

**The candidate set.** A row is a candidate when it carries no
`config:materialized` audit event — that event is the ownership marker the
store checks — and its effective state is `active` or `credential_missing`. A
`disabled` row is not imported: a disabled declaration carries no secret
binding, so importing it would retract the credential the row still holds. A
retired row is not imported: the provisioner's delete path owns an explicit
removal, and a rotation's row has already left the file.

**The shadowing rule.** A declaration already in the file wins over the row
for the same id: the import does not rewrite it, and it adopts the row
instead, so the file's declaration projects onto that row. A row whose
declaration vanished is a removal and is never an import candidate.

**Adoption.** `materialize_declaration` answers `Conflict` for a row that
carries no `config:materialized` event, so the import records that event for
every row it takes. The event is the ownership marker; there is no second
mechanism and no new column.
`ProviderConnectionStore::adopt_config_materialized`
(`crates/codegg-core/src/provider_connections.rs`) writes it without touching
the definition columns or the revision. The marker is written *after* the
file, never before: a marker without a declaration would let the reconcile
pass purge the row it was meant to describe.

**The provider id is recovered from the binding.** The row's `provider_kind`
column is the storage key of the provider kind and reads `openai_compatible`
for a provider whose id is `custom`, so the declaration's `provider_kind` — the
provider id — is taken from the row's `secret_provider_ref`, with the column
as the fallback for a row that carries no binding.

**One write, and a receipt.** Every declaration the import writes lands in
one atomic multi-delta replace (`codegg_config::config_write::apply_deltas_to_path`),
so the file never holds half an import. A durable receipt —
`connection-import.json` beside the configuration file, written through a
temporary name and a rename — names the run id and the ids the run took. It is
a record, not the idempotence mechanism: the ownership marker is what makes a
second run take nothing. A dry run writes nothing at all — no file, no event,
no receipt — and its report names what a real run would take.

**A declaration the file would refuse is never written.** The import resolves
every candidate through the same `ConnectionDeclaration::resolve` the
reconcile pass uses and validates its endpoint against its TLS policy, so a
row whose display name is not addressable or whose endpoint and TLS policy
disagree is reported as skipped instead of written.

Covered by `the_import_writes_one_declaration_per_unrecorded_row`,
`a_second_import_takes_nothing_and_leaves_the_file_alone`,
`the_import_adopts_a_row_the_file_already_declares`,
`a_dry_run_import_writes_nothing` and
`the_imported_declaration_projects_onto_the_row_it_describes` in
`src/core/eggpool.rs`, and
`the_connection_import_request_round_trips_without_secrets` in
`crates/codegg-protocol/src/core.rs`.

### Provider-Neutral Provisioning (M002)

`ProviderConnectionProvisioner` (`src/core/eggpool.rs`; historical alias
`EggpoolProvisioner`) provisions every catalog provider through one
sequence: validate/normalize → staged journal → operation-owned protected
credential write → bounded probe/model discovery → one final transaction
publishing connection, health, catalog, and committed provisioning state.
No network I/O happens inside the final transaction.

#### Duplicate-guard semantics (M002)

Two independent guards govern a duplicate attempt, and they own different
concerns:

- **Active connection → replacement.** Re-running `/connect` for a provider that
  is already connected *replaces* that connection rather than refusing. This
  is the normal credential-rotation path (a new key, a changed plan), and
  refusing forced the user to discover `/connections`, tombstone the connection
  by hand, and only then re-add the very provider they were updating.

  Replacement is decided before the probe but executed after it. The existing
  connection is recorded as *superseded* and carried through provisioning; the
  tombstone and the new row are published in the **same transaction** in
  `finalize`, which is only reached once the new credential probes
  successfully. So a bad key fails without destroying a working configuration —
  `a_failed_replacement_leaves_the_previous_connection_intact` pins this.

  The superseded row follows the same projection as
  `ProviderConnectionStore::delete`: the legacy `provider_connections.state`
  CHECK only admits `active`/`disabled`/`credential_missing`, so the row moves
  to `disabled` while the authoritative tombstone is recorded in
  `provider_connection_lifecycle` (+ `provider_connection_tombstones` and a
  `replace:superseded` audit event). Its credential record is pruned after
  commit, subject to the rule below: leaving it would leave two records for one
  provider, and the turn resolver refuses such a store as ambiguous rather than
  picking one.
- **In-flight operation** — a `provider_provisioning` row in a *non-terminal*
  state (`staged`, `probing`) for the same idempotency key means an equivalent
  operation is already running, and returns `Conflict`.

Terminal journal states (`committed`, `failed`, `cancelled`) must **not** count
as duplicates. `idempotency_key` is `UNIQUE` for the lifetime of the row, so
counting a terminal row would make the very first successful connect block
every later attempt at that provider — the user saw
`connection_conflict: an equivalent connection or provisioning operation
already exists` on every `/connect` attempt and could add no providers at all.
Superseded terminal rows are therefore retired (deleted) before the new
operation is staged, so the new attempt owns the key. `reconcile_once` still
fails genuinely abandoned `staged`/`probing` rows on daemon restart; that
crash-recovery path is unchanged and is what keeps a real stuck attempt from
being mistaken for concurrency.

Covered by `tests/core_daemon/provider_reconnect_e2e.inc` (reconnect after removal, retry
after rejection, and live-duplicate rejection) and by
`committed_provisioning_row_does_not_block_reconnecting_same_provider` /
`concurrent_equivalent_provisioning_still_conflicts` in `src/core/eggpool.rs`.

- The setup definition selects the endpoint policy (`Fixed`,
  `OptionalOverride`, `RequiredEndpoint`, `ProxyPreset`), the credential
  contract, and the probe strategy. Eggpool is a `ProxyPreset` (default
  port 11300) using the same compatible transport as any local proxy;
  `custom` is the endpoint-requiring generic OpenAI-compatible entry.
- `setup_catalog.rs` is CodeGG's single pre-credential provider-definition
  authority (C002). Fixed base-URL constants are shared with the
  `additional` constructors and native defaults (`Anthropic`,
  `OpenCode Zen`, `MiniMax`, `OpenRouter` route through catalog constants;
  native OpenAI keeps its literal plus a consistency test to avoid an
  intra-crate cycle). Fixed definitions win over caller-supplied endpoints
  so a hand-built descriptor cannot silently repoint a fixed upstream.
- Compatible endpoint validation is split (C002):
  `normalize_compatible_base_url()` accepts only explicit `http(s)`
  endpoints, preserves supplied port/path, and never injects `:11300`;
  `normalize_eggpool_base_url()` retains the Eggpool preset (host shorthand
  + default `:11300` + TLS policy). `CompatibleProbe` (generic) backs the
  provider-neutral `Compatible*` aliases; `EggpoolProbe` remains the preset
  wrapper. Provisioning (`src/core/eggpool.rs`) validates through the generic
  probe so custom upstreams without a port never gain `:11300`.
- Strict provisioning and best-effort runtime discovery share one bounded
  compatible `/models` core (C002): `parse_compatible_models_response()`
  with response-byte (1 MiB), model-count (256), and string-length (256)
  bounds, OpenAI-compatible list-shape normalization, and deterministic
  duplicate-ID handling. Provisioning fails closed with redacted reason
  codes; `OpenAiCompatibleProvider::models()` falls back to configured
  seeds on any transport/status/parse/bound failure. Redirects stay
  policy-distinct (strict disallows, ordinary client follows) without a
  second parser.
- `ProviderCatalog` constructs the provider through the canonical catalog
  builder (`build_durable_provider`, also used by
  `ProviderConnectionFactory`) and calls `Provider::models()` behind the
  operation cancellation/timeout boundary, normalizing into the bounded
  catalog. Specialized implementations (xAI custom config, OpenCode Go
  session affinity, MiniMax/OpenRouter/Zen native transports) keep their
  own builders instead of being coerced to generic transport.

### Embedded OAuth Provider Connections (Eggpass)

Two setup-catalog entries connect through OAuth instead of a static
credential:

| ID | Display name | Auth flow | Endpoint | Construction |
|---|---|---|---|---|
| `xai_oauth` | x.ai (OAuth) | `SetupAuthFlow::OAuthDevice` | `https://api.x.ai/v1` | `SetupConstruction::XaiOAuth` |
| `chatgpt_oauth` | ChatGPT (OAuth) | `SetupAuthFlow::OAuthLoopback` | `https://api.openai.com/v1` | `SetupConstruction::ChatGptOAuth` |

Both are `CredentialCapability::BearerOnly` and fixed-endpoint definitions.
`ProviderConnectionProvisioner::create` rejects a static credential for them
with `oauth_flow_required` (`EggpoolError::OAuthFlowRequired`);
`create_oauth_connection` is the only creation path and runs the same probe
and publication pipeline after the daemon flow completes. The connection's
credential binding points at the provider id/account where the OAuth record
is stored, so selection, rotation and deletion use the normal connection
store.

**Upstream ownership.** Root `Cargo.toml` and
`crates/codegg-providers/Cargo.toml` pin `eggpass-auth` and
`eggpass-provider` to one git revision; `eggpass-auth` owns PKCE, state
validation, device polling, authorization-code exchange, token refresh and
revocation; `eggpass-provider` owns the ChatGPT Responses translation and
field policy plus catalog normalization. CodeGG does not reimplement either.
`codegg-providers/src/oauth.rs` supplies the host side:
`OAuthProviderKind::provider_config` builds the pinned upstream provider
profile (including the persisted ChatGPT installation host id),
`StoreOAuthBridge` adapts `CredentialStore` to eggpass-auth's
`CredentialStore` trait, and `OAuthBinding::from_store` returns a shared
`TokenManager` per store/provider/account so concurrent requests coalesce
refresh. A rotated refresh token written by upstream is persisted back into
the encrypted envelope; a missing or corrupt envelope produces a typed
`AuthError::Invalid` re-auth error.

**Adapters.** `ChatGptProvider` (`chatgpt.rs`) is Responses-only: it encodes
the CodeGG Chat request, translates it with `chat_request_to_responses`,
applies the upstream `REQUEST_POLICY` via `apply_policy` (forced
`stream: true`, `store: false`, input array, forbidden fields
stripped/refused), parses streamed Responses events through
`ResponsesToChat`, and normalizes `/models` through
`normalize_catalogue` with `CatalogueKind`. There is no Chat Completions
fallback. OAuth x.ai uses `OpenAiCompatibleProvider` at the fixed base URL
with the OAuth bearer credential, so its wire path is ordinary Chat
Completions. Each adapter calls its `OAuthBinding` for `access_token()`
before a request and makes one bounded `force_refresh(failed_token)` retry
after a 401.

**Flow boundary.** Flow state, the loopback listener, cancellation, expiry,
non-secret snapshots and deletion cleanup live in the daemon
(`src/auth/oauth.rs`; see `architecture/auth.md`). The provider crate
never holds flow state. Test-only origin redirection for OAuth providers is
compiled only under `cfg(test)` or the opt-in `capture-test-support`
feature (`set_oauth_test_base` / `OAuthTestBaseGuard`); no config,
protocol or environment key can reach it in a shipped build.

### Model Addressing: KIND:NAME/MODEL

A model string names exactly one connection. One grammar owns it —
`ModelAddress::parse` in `crates/codegg-core/src/session/qualified_model.rs` —
and one store-backed resolver, `resolve_qualified_model`, turns it into a
connection. Every surface that accepts a model string resolves through them:
`/models`, config `model`, `codegg exec --model`, `codegg models` and
headless.

Precedence, highest first:

| spelling | meaning |
|---|---|
| `other:ID/MODEL` | the `ProviderKind::Other` storage key; `ID` is the kind |
| `KIND:NAME/MODEL` | one named connection of `KIND` |
| `KIND/MODEL` | the one active connection of `KIND` (legacy) |
| `MODEL` | provider-only legacy form; resolution reports it unresolved |

The `other:` rule wins outright: a provider segment beginning with `other:` is
consumed as a storage key before the name separator is considered, so
`other:opencode_go/gpt-5` addresses kind `opencode_go` and reports the bare
`opencode_go` key.

A name is written between the first colon and the first slash. A name
containing a slash, or beginning or ending with whitespace, cannot round-trip
through a model string; a name containing a colon does round-trip today,
because the split takes the first colon. New names are restricted at creation
by `is_grammar_safe_name` (ASCII letters, digits, `.`, `_`, `-`), so the
grammar never depends on that. Rows created before the restriction stay
usable through the session pin and `/connections`; a string that tries to name
one is refused as unknown with the names that do exist, never split on a
guess.

Refusals are typed and distinct. `UnknownConnectionName` carries the name
tried and the names available; `NotSelectable` carries the name and the
state; `ModelRequired` names the key to complete. A name that matches no
active connection of its kind is never retried against another kind and never
substituted.

#### The registration key

`ProviderRegistry` is keyed by a **registration key**, which is the identity a
turn resolves to and is distinct from `Provider::id()`:

- a kind with exactly one active connection registers under the bare kind
  (`openai`), identical to the pre-grammar behaviour;
- a kind with several registers one instance per connection under
  `openai:alpha` and `openai:beta`, and no bare entry;
- `get` answers an exact key, otherwise scans by `id()` and **refuses when
  that scan is ambiguous** — a credential is baked into each instance, so
  picking one would silently rotate a user's key;
- `get_any_of_kind` answers a capability question from any instance of a kind.
  Capability is identical across instances of one implementation, and it must
  never choose the credential for a request.

`connection_credential_locators` emits one locator per active connection under
its registration key. A disabled or credential-missing connection contributes
none. The siblings that make a key named are the ones that can actually become
pins — a connection whose `secret_provider_ref` is not the provider kind never
registers that kind, so it contributes the bare key instead of forcing a name
onto a registration that does not happen. `turn_registry_locators` adds the
pinned connection's own locator for a kind the locator read could not speak for.

The key is the answer every surface resolves *to*, so no surface re-decides it:
`resolve_turn_provider` returns it, and `resolved_provider_key` /
`pool_resolved_provider_key` carry it to `codegg exec`, a headless run and
inline edit. A string the catalog cannot place keeps the key as written, and the
exact registry lookup then refuses rather than guessing.

#### Rotation keeps the sessions that pinned it

A `/connect` under an existing name at the same endpoint, TLS policy and scope
is a rotation: `create_connection` publishes a new row and retires the
superseded one, and `EggpoolProvisioner::finalize` re-points every session
pinned to the retired id in the same transaction that publishes the
replacement. The move is identity-only by construction — a name that would
move the endpoint, the TLS policy or the scope is refused as `NameTaken`
before provisioning runs.

A session pinned to a connection that was not re-pointed is refused with the
connection's **display name** and its state, the UUID kept as a detail. A
selection write that loses the revision race answers the same way: the
`selection_revision_conflict` refusal carries the display name and the revision
the store holds, so a reload-and-retry names the row it is about.
`classify_durable_model_selection` stays read-only: it classifies, it never
mutates the session row, and it never substitutes another model.

### Connection Qualification Semantics (M010)

Catalog reachability and credential verification are **separate** facts about
a provider connection, and the code keeps them separate in the type system
(`crates/codegg-providers/src/qualification.rs`).

- `CatalogOutcome` (`Available` / `Unavailable` / `Rejected`) is a transport
  and catalog verdict. It has no authentication variant at all: a public
  `/models` endpoint answering 200 proves reachability, not credential
  validity. `CatalogOutcome::is_authentication_rejection()` returns `false`
  unconditionally, and the failure reasons carry no credential meaning
  (`CatalogUnavailable`: `Unreachable` / `Timeout` / `TlsFailed` /
  `Cancelled`; `CatalogRejected`: `InvalidJson` / `Oversized` / `Empty` /
  `UnsupportedApi`).
- `CredentialVerification` (`Verified` / `Unverified` /
  `AuthenticationFailed` / `NoCredentialRequired`) is the credential verdict.
  `Unverified` is a durable first-class state meaning "configured, and no
  authenticated operation has accepted this credential yet".
- `SetupProbeStrategy::credential_evidence()` declares what a strategy may
  prove: `CredentialEvidence::CatalogOnly` (never verification) or
  `CredentialEvidence::Authenticated` (a genuinely authenticated,
  non-billable metadata request). `ProviderCatalog` →
  `CredentialEvidence::CatalogOnly`; `AuthenticatedCompatibleCatalog` →
  `CredentialEvidence::Authenticated`. Two catalog entries use the
  authenticated strategy (`eggpool` and `custom`); the other 18 use
  `ProviderCatalog`.
  `CredentialVerification::from_probe` is the only place a probe may derive
  a credential verdict: `Authenticated` + an available catalog →
  `Verified`, every other combination → `Unverified`, and an explicit
  authentication rejection → `AuthenticationFailed`.
- **Only a real completion verifies a credential.** No metadata request can,
  however strictly it is authenticated. Measured against the real OpenCode Go
  gateway (`https://opencode.ai/zen/go/v1`): `GET /models` with a bogus bearer
  answers 401, but `GET /models` with **no** `Authorization` header answers
  **200**. A key with no active entitlement therefore passes catalog discovery
  and fails every completion with `403 An active OpenCode Go subscription is
  required`. Verification is a separate bounded step
  (`CompatibleCredentialProbe`), run against a model the same probe already
  discovered, that spends one real completion with `max_tokens = 1` under a 10s
  deadline and the caller's existing cancellation token. The request is built
  for the surface the shared profile resolved for that model
  (`provider_profile::resolve_route` → Chat / Responses / Messages), never a
  hardcoded Chat body that the surface would reject before it evaluated the
  credential. It is the only path that may produce `Verified`.
- The verification step is deliberately asymmetric about failure:
  a typed 401/403/407 fails the whole probe (`ProbeReason::AuthenticationFailed`),
  so a rotation cannot commit a dead key; an empty catalog, an unresolved wire
  mapping, a timeout, a cancellation, or any non-authentication status yields
  `Unverified` — honestly unknown, never a promotion and never a rejection.
- The verification step costs one token of a real completion. That is the
  price of not billing a user for a false "verified", and it is bounded to one
  token per rotate/refresh rather than per turn.

Durable state: `provider_connection_health.credential_status` (migration v69,
additive `ALTER TABLE ... ADD COLUMN` with a CHECK constraint mirroring the
enum's codes). Existing rows default to `'unverified'`, the conservative
mapping — nothing in the pre-v69 schema recorded authenticated evidence, so
no historical row can honestly be promoted. `ConnectionHealthDto` gained an
additive optional `credential_status`, so older clients are unaffected.

Revision-safe runtime feedback: when a turn is bound to the session's selected
connection, `daemon_turns` installs a
`ProviderConnectionCredentialReporter` (`src/core/provider_qualification.rs`)
into the agent loop. The terminal outcome of the provider turn — classified
from `ProviderError::error_class()`, never string matching — writes
`credential_status` with `WHERE connection_id = ? AND revision = ?`, so a
verdict for a rotated-away credential is discarded. Inconclusive outcomes
(transient transport, timeout, rate limit, cancellation) write nothing at all.

Policy on the other write paths:

- **Provision**: catalog discovery alone commits `unverified`; the probe
  commits `verified` only when its bounded verification completion is accepted.
- **Rotate**: installs a new credential, so the verdict is re-derived from
  the new probe rather than inherited. A completion-level rejection fails the
  rotation with `RotationError::CredentialRejected` (reason code
  `credential_authentication_failed`): the staged secret is dropped, the
  rotation never commits, and the previously bound credential keeps its own
  durable verdict.
- **Refresh**: rediscovers the catalog for the *same* credential, so the
  credential axis is preserved unless this refresh's own verification
  completion was accepted. A routine catalog refresh cannot erase a durable
  `verified` verdict or a genuine `authentication_failed`. Refresh failures
  likewise only move the credential axis on a typed 401/403
  (`RefreshError::CredentialRejected`); a cancelled or timed-out refresh
  leaves `credential_status` byte-for-byte untouched.

Operator-visible messaging must state the two axes separately
(`connect_success_message`); a single unqualified "connected" message asserts
credential validity that catalog discovery never established.
`scripts/check_provider_qualification.py` guards the contract.

**Every persisted catalog is wire-qualified.** Provision and refresh/rotate
discover through *different* probes and both must apply the same filter:

- Provision goes through `probe_provider_catalog` → `build_durable_provider` →
  `Provider::models()`, which already drops every id the shared profile has no
  reviewed wire mapping for (`qualify_models`).
- Refresh and rotate go through `probe_with_options` → the provider-neutral
  `CompatibleProbe`, which is a pure `GET /models` availability read.
  `qualify_routable_models` applies the filter there.

The filter is scoped to providers the shared profile adapts
(`shared_provider_id` is `Some`); every other upstream keeps all its models,
because there is no reviewed contract to qualify against and inventing one would
strip models from generic OpenAI-compatible providers.

The observable consequence of getting this wrong is severe and quiet: an
unqualified catalog advertises models that fail closed at `wire_unresolved`
before any request is built, and alphabetical order puts the worst offenders
first. Measured on OpenCode Go: upstream advertises 37 models, the profile
routes 30, and `cat-jam-free` sorts first while having no mapping — so the very
first row a user lands on could never work. Qualification that empties a
non-empty upstream catalog fails the probe with `ProbeReason::EmptyCatalog`
rather than committing an empty catalog, which would strand the connection at a
revision with no rows and report zero models.

The catalog revision digests the **stored (qualified)** rows on both paths, so
"catalog changed" means what a user can actually select changed, and a refresh
against a freshly provisioned connection does not bump the revision for a
difference nobody can observe.
- Built-in endpoint dispositions (C002, first-party review 2026-10-02):
  OpenCode Go corrected to `https://opencode.ai/zen/go/v1` (chat,
  responses, messages, and `/models` under that prefix per
  `https://opencode.ai/docs/go/`); Together retained at
  `https://api.together.xyz/v1` (legacy documented prefix; current
  canonical `https://api.together.ai/v1` serves the same `/v1` API — no
  silent repoint authorized). Static model lists are conservative fallback
  seeds, not exhaustive availability claims; live discovery is preferred
  where supported and stale-but-valid IDs are documented, not churned.
- Durable rows preserve implementation identity: native transports keep
  first-class storage keys, everything else stores `other:{id}`, and
  pre-existing `eggpool`/`openai_compatible` rows resolve through the same
  factory.

Operator flow: connect -> select -> rotate -> refresh -> disable -> delete
(removes the row) -> purge (finishes a delete that references blocked).

**Delete is one action, not two.** `d` tombstones and immediately purges
(`ProviderConnectionStore::delete_permanently`, reached through
`ProviderConnectionProvisioner::delete` so the credential binding is dropped
exactly as `p` drops it). The tombstone stays the first step because the
compatibility projection in `provider_connections` may not hold a state its
CHECK rejects, and because a racing reader must see a tombstoned row rather
than a vanished one. `Blocked` is reported with the concrete blockers
(provisioning operation ids, active runtime ids) and leaves
the tombstone for `p`; the previous tombstone-only behaviour reported nothing
and left the user with a row that looked deleted.

**A delete releases its session history; only in-flight work blocks it.** A
`selected_session` reference is bookkeeping, not a live handle: nothing is
executing and the session outlives the connection it was pinned to. Counting it
as a hard blocker made a connection permanently undeletable as soon as any
session had ever selected it, with no operator action that could clear it — one
`eggstackmain` row accumulated 43 genuine references and became unreachable in
the UI while still listed. `release_session_references`
(`crates/codegg-core/src/provider_connections.rs`) therefore drops the matching
`provider_connection_references` rows, so the session history can never hold a
purge hostage. `active_runtime` and `provisioning_operation` describe work
that is still running, so `purge` keeps blocking on those, and
`purge_eligibility` still reports session counts for callers that ask before
deleting.

**A removal leaves the session's pin dangling.** The removal does *not* clear
`session.provider_connection_id`. A removal changes what a session runs on, and
that change has to be visible: the pin stays, the row behind it is gone, and
`classify_durable_model_selection` (`src/core/session_selection.rs`) reports
`ConnectionMissing`. The turn path (`src/core/daemon_turns.rs`) refuses that
classification with the `connection_missing` code and
`pinned_connection_missing_message`, so the turn never falls back silently to
the ambient store — it would run the turn on a provider the user never chose.
Only an explicit re-selection clears the pin. This is a deliberate change from
the earlier contract, which cleared the pin together with the reference rows:
that made the removal invisible, and the session quietly fell back to the
ambient store. C004 WP-D owns the change and its closure record reconciles
the divergence from the C003 plan's wording.

**The journal is the audit trail, and it is enough.** A rotation is recorded
as `replace:superseded` and an explicit removal as `transition:tombstoned`,
and `retired_by_replacement` (`src/core/eggpool.rs`) reconstructs the
difference from those two actions: a rotated row survives its declaration's
departure, and a row pending a purge keeps both its tombstone and the event
that says why. The pending-removal set is therefore readable from
`provider_connection_audit_events` alone, so no table is added. A *completed*
purge removes the row and its audit events together — the removal is finished
and there is nothing left to reconstruct.

**Every lifecycle verb is bound *and* printed.** `/connections` binds
`e` enable/disable, `d` delete (confirm), `R` rotate, `r` refresh, `u` restore,
and `p` purge (finishing a delete that references blocked), and the dialog
renders all of them on a legend row. Enter selects
the highlighted connection/model pair for the session and nothing else, so a
dialog that hid its verbs read as model-picking with no way to repair a bad
credential — the exact situation a user reaches *because* their key stopped
working.

**Rotation names the connection being rotated.** `App::open_connection_rotation_dialog`
derives its `ProviderInfo` from the target connection's `provider_kind`
(stripping the `other:` prefix, which is how `other:opencode_go` is stored) and
its `display_name`. It used to construct a fixed `eggpool`/`Eggpool` row, so
rotating an OpenCode Go credential prompted for an Eggpool one — the correct
action against the wrong subject, with nothing on screen to contradict it.
The subject is named on the dialog and nowhere else. The same paragraph used to
reach the operator twice: a toast repeated it as "Rotating `<provider>` credential
(probe in progress)…", from a second copy of the derivation
(`App::rotation_provider_label`) that was itself left hardcoded to Eggpool for a
while after the dialog row was fixed. The toast is gone — it was an echo of the
operator's own submit — and the wait it used to announce is now a line the
dialog's Review step renders while `operation_id` is set, so a probe in flight
is still visible without a second surface claiming the same state.

**A failed rotation says so.** The completion arm clears the failed credential
(out of memory hygiene) and sets a dialog error naming the failure and the now
empty field. Clearing alone left the masked input blank on `EnterApiKey` with no
message, which read as a silent re-prompt for the same key.

### Provider-Neutral `/connect` TUI (M003)

`/connect` is the provider onboarding surface. It opens in a short loading
state, fetches the secret-free setup catalog through
`CoreRequest::ProviderSetupList`, and renders one selectable row per catalog
entry. Eggpool appears as one ordinary upstream choice (a proxy preset with
its host/port/TLS form), never as the command's hard-coded meaning.

The dialog branches on the catalog endpoint policy with a small typed form
enum — fixed secret-only, optional endpoint override, required endpoint, and
the Eggpool proxy preset — plus an explicit API-key/bearer choice exactly
when the catalog admits both. OAuth entries (`auth_flow` of `oauth_device` or
`oauth_loopback`) skip endpoint and credential fields, collect only the
optional display name, and show their auth flow on the review step. Submit
sends the generic `CoreRequest::ProviderConnectionCreate` request for static
entries; for OAuth entries it sends `ProviderOAuthBegin` and enters
`ConnectStep::OAuthWaiting`. The dialog renders only the non-secret
`ProviderOAuthFlowDto`: device flows show verification URI/user code and
instructions, loopback flows show the authorization URL, terminal states show
completed/failed/cancelled/expired with bounded error metadata, and Esc
cancels a pending flow (`ProviderOAuthCancel`) before closing. A polling task
sends `ProviderOAuthStatus` and dispatches `TuiCommand::OAuthFlowUpdated`;
completion records one toast/transcript notice and refreshes the connection
selection. On success the existing connections/model projections refresh.
`/connections` remains the management surface for durable connections, and
model selection stays with the provider-connection selection subsystem.

## Key Types & APIs

### Provider Trait (`provider_core.rs:88`, `#[async_trait]` at `:83`)

```rust
#[async_trait]
pub trait Provider: Send + Sync {
    fn id(&self) -> &str;
    fn name(&self) -> &str;
    fn clone_box(&self) -> Box<dyn Provider>;
    async fn stream(&self, request: &ChatRequest)
        -> Result<EventStream, ProviderError>;
    async fn models(&self) -> Result<Vec<ModelInfo>, ProviderError>;
    async fn discover_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.models().await
    }
    async fn ping(&self) -> Result<bool, ProviderError> {
        self.models().await.map(|m| !m.is_empty())
    }
}
```

`discover_models` and `ping` have **default implementations** that delegate
to `models()`, so an implementation only has to override them when
discovery is materially different from the listing (or to make a cheap
health check).

### ProviderCapabilities (`crates/codegg-providers/src/provider_core.rs`)

Per-provider capability flags for tool deferral, request limits, hosted
programmatic tool calling, and adapter-declared prompt-cache behavior. Relevant
fields are shown below:

```rust
pub struct ProviderCapabilities {
    pub supports_defer_loading: bool,
    pub supports_tool_references: bool,
    pub max_tools_per_request: Option<usize>,
    pub supports_responses_api: bool,
    pub supports_hosted_programs: bool,
    pub supports_client_owned_nested_calls: bool,
    pub supports_hosted_continuation: bool,
    pub hosted_languages: Vec<String>,
    pub max_response_items: Option<usize>,
    pub max_nested_calls: Option<usize>,
    pub requires_fingerprint: bool,
    pub supports_output_schema: bool,
    pub max_result_size: Option<usize>,
    pub max_tool_calls_per_program: Option<usize>,
    pub prompt_cache_mode: PromptCacheMode,
    pub max_prompt_cache_breakpoints: Option<usize>,
    pub strips_reasoning_effort: bool,
}
```

#### Prompt-cache capability and usage

`prompt_cache_mode` is declared by the adapter, not inferred from a model id.
`PromptCacheMode` distinguishes `None`, `AutomaticPrefix`, and
`ExplicitBreakpoints`; the conservative default is `None`, and production
routes remain there until they have wire-qualified evidence.
`max_prompt_cache_breakpoints` bounds explicit-marker requests.
`ProviderPromptCacheHints` is per-request policy passed to the canonical
bridge.

`wire::apply_prompt_cache_hints` emits markers only for
`ExplicitBreakpoints`, bounded by the request hint and the canonical maximum:
`cache_control: {"type":"ephemeral"}` for the final tool and
`prompt_cache_breakpoint: {"mode":"explicit"}` for eligible final system
text. Other modes do not receive these explicit markers. The mapping is not
evidence to opt a production adapter in; keep the default conservative without
route-specific evidence.

`TokenUsage::cache_write_tokens` and
`NormalizedProviderUsage::cache_write_tokens` are optional. The wire adapter
reports a write count only when its canonical usage semantics are reported and
unambiguous; when a distinct cache-creation count is also present it leaves the
normalized write count unavailable rather than summing counters. Missing
remains `None`, reported zero remains `Some(0)`, and
`NormalizedProviderUsage::total_tokens()` excludes cache writes.

Helper predicates: `can_host_programs()` (responses API **and** hosted
programs) and `full_hosted_support()` (adds client-owned nested calls and
continuation).

`for_provider(id)` returns capabilities for anthropic (defer loading, tool
references) and openai (full Responses API, hosted programs, nested calls).
Others default to no special capabilities.

Which reasoning dimensions a *surface* can express is not a capability flag:
it is the wire kernel's authority, and CodeGG does not re-decide it per
provider. The representability is therefore pinned by per-surface encoding
fixtures over the shared codec (see "Reasoning intent at the wire boundary"
below), not implied by the bridge. The per-*model* facts — whether a model
accepts an effort label at all, and whether it can be turned off — are a
separate authority and are not settled here.

### ChatRequest (`provider_core.rs:264`)

```rust
pub struct ChatRequest {
    pub messages: Vec<Message>,
    pub model: String,
    pub tools: Option<Vec<ToolDefinition>>,
    pub system: Option<String>,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub max_tokens: Option<usize>,
    pub response_format: Option<ResponseFormat>,
    pub thinking_budget: Option<usize>,
    pub reasoning_effort: Option<String>,
    pub context: ProviderRequestContext,
}
```

`ProviderRequestContext` is a bounded transport projection of the owning
runtime's canonical session identity:

```rust
pub struct ProviderRequestContext {
    pub session_id: Option<Arc<str>>,
    pub wire_policy: Option<Arc<ProviderWirePolicy>>,
    pub reasoning: ReasoningControl,
}
```

`ReasoningControl` is the request's own explicit reasoning instruction and
carries the one state the two selection fields above cannot express:

```rust
pub enum ReasoningControl {
    Unspecified, // no instruction: the selection, or the provider default, applies
    Disabled,    // explicitly off — a wire-visible instruction, not an absence
    Enabled,     // on, with no depth label: the binary thinking-on dimension
}
```

The concrete selection stays on `ChatRequest` itself: `reasoning_effort` is a
`String` (an open, provider-scoped label carried verbatim) and `thinking_budget`
is a token count carried verbatim. Effort and budget are mutually exclusive.

`ProviderWirePolicy` (`provider_core.rs:249`) is the immutable model-adapter
projection carried alongside the session identity: `tool_aliases`,
`argument_aliases`, `allow_private_reasoning_round_trip`,
`include_reasoning_content`, `enable_thinking`, `tool_choice`, and
`max_parallel_tools`. It is adapter policy, not request intent: the request's
own reasoning instruction is `ReasoningControl`, and the two are never merged.

It is not model input and is never serialized into the request body. The turn
runtime validates and attaches the existing CodeGG session identity; retries,
continuations, and fallback providers pass it through unchanged. It is not a
free-form header map.

Direct provider callers remain responsible for projecting the identity of
their owning logical operation before calling `Provider::stream()`: nested
agent tools use `ToolExecutionContext.session_id`, research reuses one
run-scoped value, and standalone operations create one invocation-scoped
value at their boundary. Providers consume this context but never generate
or persist it.

### Message (`provider_core.rs:379`)

Tagged enum (`#[serde(tag = "role")]`): `System`, `User` (Vec<ContentPart>),
`Assistant` (Vec<ContentPart> + tool_calls), `Tool` (tool_call_id + content).

### ContentPart (`provider_core.rs:444`)

Untagged enum: `Text { text }`, `Image { image_url }`, `Audio { data, media_type }`,
`Document { data, media_type, name }`, and `Reasoning { text, visibility }`.
`Reasoning.text` is `#[serde(skip)]` — never serialized on the wire. Max 256KB.
Image, audio and document parts are gated by the request’s resolved
`ProviderWirePolicy.media` before provider encoding; encoder support alone does
not establish model capability.

### ChatEvent (`provider_core.rs:491`)

Streaming response events: `TextDelta`, `ReasoningDelta`, `ToolCall`,
`ToolResult`, `Finish { stop_reason, usage }`, `Error`.

### ToolDefinition (`provider_core.rs:533`)

```rust
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
    pub defer_loading: Option<bool>,
}
```

Methods: `to_openai()`, `to_anthropic()` — convert to provider-specific
wire format. Both handle `defer_loading`.

### ModelInfo (`provider_core.rs:581`)

```rust
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub context_window: usize,
    pub max_output_tokens: Option<usize>,
    pub supports_tools: bool,
    pub supports_vision: bool,
    pub variants: Vec<ModelVariant>,
}
```

### ProviderRegistry (`provider_core.rs:592`)

```rust
pub struct ProviderRegistry {
    providers: BTreeMap<String, Box<dyn Provider>>,
}
// new(), register(), get(), list()
```

The map is a **`BTreeMap`, not a `HashMap`**, and that is load-bearing:
`ProviderRegistry::list()` feeds the model catalog, so its order decides
which provider's models come first — and consumers fall back to `models[0]`
when they have no explicit selection. A `HashMap` iterates in `RandomState`
order, which is reseeded per process, so "the first provider" changed on
every launch, silently routing turns to whichever backend hashed first.
Sorted keys make the catalog stable.

`register_as(key, provider)` stores under an explicit **registration key**
(see Model Addressing; the key is `KIND` or `KIND:NAME`), while `register`
stores under `Provider::id()`. `get(key)` answers an exact key and otherwise
scans by `id()`, refusing when several instances share one because the
credential lives inside the instance. `get_any_of_kind(kind)` is the
capability-only accessor and must never select a credential for a request.

### ProviderCapabilities::for_provider (`crates/codegg-providers/src/provider_core.rs`)

Returns provider-specific capabilities. Anthropic: `supports_defer_loading`,
`supports_tool_references`, `max_tools_per_request: None`. The direct OpenAI
Chat Completions adapter does not advertise deferral; it sends all authorized
definitions without `defer_loading`. OpenAI still has hosted Responses
capabilities, which are separate from this chat tool-palette capability.
OpenAI also has `max_tools_per_request: Some(128)`,
`supports_responses_api`, `supports_hosted_programs`,
`supports_client_owned_nested_calls`, `supports_hosted_continuation`,
`hosted_languages: ["python"]`, `max_response_items: Some(100)`,
`max_nested_calls: Some(50)`, `requires_fingerprint: false`,
`supports_output_schema: true`, `max_result_size: Some(1024 * 1024)` (1 MB),
`max_tool_calls_per_program: Some(50)`. **Azure, OpenRouter, and OpenCode
Zen** get `strips_reasoning_effort: true` and otherwise default, and every id
in `OPENAI_COMPATIBLE_STRIPPING_PROVIDERS` gets the same flag because the
generic compatible contract strips the field for it. Any other id returns
`Self::default()` (all flags false, all limits `None`). The reviewed
passthrough ids in
`openai_compatible::OPENAI_COMPATIBLE_REASONING_EFFORT_PASSTHROUGH_PROVIDERS`
(currently `openscale`) are deliberately not in the stripping list, so the
flag stays `false` for them.

The three adapter ids must stay in lockstep with the `omit_openai_fields`
calls in `azure.rs` / `openrouter.rs` / `opencode_zen.rs`; the compatible
list and the passthrough list are pinned to the real `build_body` behaviour and
to each other by the `provider_core` tests.

### EventStream (`provider_core.rs:67`)

```rust
pub type EventStream = Pin<Box<dyn Stream<Item =
    Result<ChatEvent, ProviderError>> + Send>>;
```

### FallbackProvider (`fallback.rs`) — library-only, NOT production

> C003: `FallbackProvider` is retained as a clearly labeled
> library/test compatibility primitive only. It is never constructed on
> any production provider registry, session, or turn path. Production
> provider-turn retry/failover ownership lives solely in
> `src/agent/provider_turn.rs` with the canonical retry taxonomy and
> unified retry budget (see below). A static guard
> (`scripts/check_provider_resilience_ownership.py`) fails if production
> provider/session code instantiates it.

```rust
pub struct FallbackProvider {
    providers: Vec<Box<dyn Provider>>,
    status_codes: Vec<u16>,
    circuit_breakers: Vec<CircuitBreaker>,
}
```

Default retryable codes: `[429, 500, 502, 503, 504]`. Iterates providers
in order. Acquisition uses atomic `try_admit()` admission; the terminal
stream outcome (clean completion or terminal stream failure) is charged
exactly once to the same slot breaker via a stream wrapper, so
mid-stream failures are visible to health. Failover happens when either
the configured status list or the canonical retry taxonomy marks the
failure retryable; permanent auth/invalid-request/model errors never
fail over implicitly.

### Retry taxonomy (`error.rs`)

`ProviderError::retry_disposition()` is the explicit
Permanent/Transient/Conditional contract; `is_retryable()` is the
compatibility surface (`true` only for Transient):

- Permanent: `Auth`, `ModelNotFound`, `NotFound`, invalid-request/policy
  `Api` (400/401/403/404/422, unknown codes default permanent).
- Transient: `RateLimit`/`RateLimited`, `Timeout`, `Stream`,
  transient `Transport` (connect/TLS/IO/hyper/pool/proxy-connect,
  refused H2 streams), transient `Api` (408/425/429/5xx).
- Conditional: `CircuitOpen` (only a half-open probe admission or
  credential refresh may retry; the turn loop never retries it blindly).

Canonical upstream stream `error` events (`CanonicalEventType::Error`) map to
transient `ProviderError::Stream` (`error_class` `stream_interrupted`) in
`wire.rs::push_event`, so `stream_with_retry_inner` retries an attempt that
fails before visible output within the configured attempt bound; after visible
output the attempt is superseded without replay. Stream framing/decoding
failures, malformed tool arguments, invalid tool-call state, and errors after
terminal completion stay permanent `Api("provider_stream", ...)`.

`Transport { kind }` carries only the secret-safe eggfetch category
(never URLs/keys). `RateLimited { retry_after }` preserves a bounded
`Retry-After` hint (clamped to `MAX_RETRY_AFTER_HINT = 60s`); adapters
extract it from response headers where available. `from_http_status()` maps 401/403 to `Auth`
and preserves numeric status codes so the taxonomy survives.

### Unified retry chain (M002) — single production owner

See [retry.md](retry.md). `RetryContext` (`retry.rs`) bounds retries:
the provider loop consumes the caller chain
(`receive_with_retry_context`, effective attempts
`min(configured retry_attempts, remaining)`, default 3, ceiling 8) and
never replenishes it. Provider inference clears any passed wall-clock
deadline (`RetryContext::for_provider_inference`) while tool and
scheduler retries keep the 300s `for_operation()` chain ceiling.
`UnifiedRetryDisposition` composes the taxonomy above with tool/scheduler
outcomes; `UncertainSideEffect` wins over Transient.

C003: `src/agent/provider_turn.rs` is the sole production
provider-turn retry/failover owner. It preserves the session-selected
provider/session and never delegates to `FallbackProvider`.

### CircuitBreaker (`circuit.rs`) — generic admission primitive, NOT a turn owner

```rust
pub struct CircuitBreaker {
    inner: Arc<CircuitBreakerInner>,
}
pub enum CircuitState { Closed, Open, HalfOpen }
```

Defaults: `failure_threshold=3`, `timeout_secs=60`, `success_threshold=2`,
`max_half_open_duration=30s`. Transitions: Closed->Open after threshold,
Open->HalfOpen after timeout, HalfOpen->Closed after success threshold.

## Registration Summary

### 15 Env-Var Providers (`register_builtin()`, `provider_core.rs:632`)

Registered if the corresponding env var is set:

| Env Var | Provider |
|---------|----------|
| `ANTHROPIC_API_KEY` | Anthropic |
| `OPENAI_API_KEY` | OpenAI |
| `GOOGLE_API_KEY` | Google |
| `OPENROUTER_API_KEY` | OpenRouter |
| `OPENCODE_ZEN_API_KEY` | OpenCode Zen |
| `MISTRAL_API_KEY` | Mistral |
| `GROQ_API_KEY` | Groq |
| `DEEPINFRA_API_KEY` | DeepInfra |
| `CEREBRAS_API_KEY` | Cerebras |
| `COHERE_API_KEY` | Cohere |
| `TOGETHERAI_API_KEY` | Together AI |
| `PERPLEXITY_API_KEY` | Perplexity |
| `XAI_API_KEY` | xAI |
| `VENICE_API_KEY` | Venice |
| `MINIMAX_API_KEY` | MiniMax |

### 17 Config+Env Providers (`register_builtin_with_config()`, `provider_core.rs:1122`)

Same 15 plus `opencode_go` (`OPENCODE_GO_API_KEY`) and `generalcompute`
(`GENERALCOMPUTE_API_KEY`). Each checks config first, then its own env var.
**Per-provider independence**: adding one via config does NOT suppress the
others. `register_builtin()` is only called as a fallback
(`provider_core.rs:1416-1418`) if the registry is empty after all
config-based attempts — a redundant safety net, not the mechanism.

`builtin_registration_order()` (`provider_core.rs:726`) lists the same 17 ids
in registration order. The setup catalog
(`crates/codegg-providers/src/setup_catalog.rs:235`) carries **20** entries:
those 17 plus `eggpool` (`EGGPOOL_PRESET_ID`), `custom`
(`CUSTOM_COMPATIBLE_ID`), and `azure` (`AZURE_ID`) — the three ids that are
reachable through a durable connection rather than through process-wide
registration. A coverage test pins the 17 registration ids to the catalog,
so a new built-in cannot land without a setup disposition.

`register_builtin_with_config_connections()` (`:1049`) is the variant for
surfaces that cannot speak for a session (model listing, provider pickers,
`codegg models`): it supplies every connection's locator, so a connection
is the authority for its own provider. Without it, a rotation left the live
record beside the orphan it replaced and the provider disappeared from
`codegg models` with `Provider not found`.

### Config-Only Providers (NOT auto-registered)

SAP AI Core, Zenmux, Kilo, and Vercel AI Gateway have constructors in
`additional.rs` (`create_sap_ai_core`, `create_zenmux`, `create_kilo`,
`create_vercel_ai_gateway`) but are **not** in
`builtin_registration_order()`, not in the setup catalog, and have no
caller anywhere in the tree. They are therefore not reachable through
config today — a `provider.<id>` config entry alone will not register them.
The generic OpenAI-compatible path for an operator-supplied upstream is
the `custom` catalog entry (`CUSTOM_COMPATIBLE_ID`), which requires an
explicit endpoint. The setup-catalog entries (`openscale`, `orcarouter`,
`fireworks`, `neuralwatt`, `ollama`, `lm_studio`, `custom`, `azure`) are
likewise not config-registered providers: they register only from a durable
connection row, through the route pin pass described under Registration Flow.

The same is true of four whole provider modules: `vertex.rs`,
`copilot.rs`, `cloudflare.rs`, and `gitlab.rs` define a `Provider`
implementation each, but none has a caller or a registration path, and
none appears in the setup catalog. They are compiled-in capability, not
reachable upstreams.

### Shared Provider Profile and Multi-Surface Dispatch (M011)

OpenCode Go serves **one provider identity across three wire surfaces**. Which
surface a model uses is not discoverable from the public `/models` response —
that response exposes model ids but no wire field — so CodeGG resolves it from
the shared EggPool provider-profile contract instead of guessing.

**Ownership.** The shared profile (`eggpool-provider-profile`, pinned at the
EggPool M001 closure revision `9ac6a1318e8db3c034b5ab54987317752d5ffea6`) owns
secret-free metadata only: base URL, per-surface paths, per-surface auth
*shape*, and exact model-to-wire hints. CodeGG retains credentials, secret
references, connection lifecycle, HTTP transport, cancellation, deadlines, and
retry/error ownership. `eggpool-wire` remains the request-grammar and stream
authority. The profile carries no secrets and never owns a credential.

**Stream liveness.** The provider imposes **no per-chunk deadline** on any of
its three surfaces, and that is a policy statement rather than an omission.
Long-stream liveness is owned by the agent layer: per-provider configurable
inactivity bounds whose defaults are 1,800 s (30 min) for stream setup, the
first streamed event and the gap between events (`ProviderTimeout`, resolved
by `provider_timeout_bounds` in `src/agent/provider_turn.rs`), plus prompt
cancellation and an attempt-bounded pre-output retry policy. A content-free
`ChatEvent::StreamActivity` from `shared_stream` in
`crates/codegg-providers/src/wire.rs` restarts the active bound when bytes
produce no visible event — a buffered tool-call argument delta or filtered
private reasoning — without marking visible output or replaying. There is no
total provider inference deadline. A provider-level chunk deadline *below*
the agent's own idle bound fires first and reports a slow but valid stream as
a provider error, so the agent's bound never applies.
That is how nine of the twelve `worklog` trials failed in the harness's
sustained scenario. Every sibling streaming surface — `openai`, `anthropic`,
`google` — passes no chunk deadline either, so OpenCode Go does not invent
one: the deadline is surface-independent precisely because it is not applied
at the provider level.

**Dependency pinning.** `eggpool-provider-profile` declares `eggpool-wire` as a
*path* dependency, and Cargo resolves a git dependency's path dependencies
against the **parent's** revision. Both pins must therefore name the same rev;
otherwise Cargo links two copies of `eggpool-wire` 0.1.0 and the workspace ends
up with two distinct `WireSurface` types, breaking the single wire-vocabulary
invariant. `scripts/check_provider_wire_boundary.py` admits exactly
`eggpool-wire` and `eggpool-provider-profile` and rejects every other
`eggpool*` package, preserving the no-EggPool-runtime boundary.

**The adapter** (`crates/codegg-providers/src/provider_profile.rs`) is a pure,
narrow projection: no I/O, no environment reads, no state beyond the parsed
embedded registry. It maps durable CodeGG ids to shared ids explicitly
(`opencode_go` → `opencode-go`) rather than renaming stored records, and exposes
`SurfaceRoute` (surface + absolute URL + auth shape + static headers).
`resolve_route` is exact and **fails closed**: a model with no reviewed hint
returns `ProfileError::WireUnresolved`. There is no Chat Completions default
and no prefix/model-family inference anywhere in the path.

**Per-surface credential application is deterministic.** Chat and Responses
send `Authorization: Bearer …`; Messages sends `x-api-key`. A surface never
receives the other's credential header. Profile-supplied static headers are
checked against the transport-owned credential, session, and content-type
headers before being attached (the M008 reserved-header rule). The stable
`x-opencode-session` header is CodeGG-owned, taken from
`ChatRequest.context.session_id`, and required on all three surfaces — a missing
session is a local pre-network failure.

**Exactly one surface per request.** `stream()` resolves model → surface →
path/auth before any network I/O and never re-resolves, so there is no
speculative retry from one surface to another after a request could have
reached model execution. Real 401/403 responses are mapped with
`ProviderError::from_http_status`, so they reach M010's credential axis. An
unresolved wire mapping is *not* an authentication error: it maps to
`ProviderError::ModelNotFound` (class `model_not_found`, permanent) so local
metadata failures cannot corrupt credential qualification.

**Direct stateless Responses.** `wire::encode_openai_responses` and
`wire::openai_responses_stream` add the ordinary stateless Responses surface on
top of the shared kernel (`WireSurface::OpenaiResponses`,
`StreamAdapterKind::OpenaiResponsesSse`). This is deliberately *not* CodeGG's
hosted/stateful Responses program subsystem in `responses_api.rs`, which is a
separate contract. `wire::encode_anthropic_messages` is shared the same way, so
a provider whose models resolve to Messages reuses one codec encoding instead of
instantiating the dedicated Anthropic provider and inheriting its base-URL or
`anthropic-version` assumptions.

**Stream decoding bounds (`wire.rs`).** Three decoder invariants are owned by
CodeGG at the call site rather than by the shared crate, because CodeGG is what
knows the wire surface it is decoding:

- **SSE frame bound** — `MAX_SSE_FRAME_BYTES` is raised to 8 MiB via
  `StreamEventDecoder::with_limit`. The shared 64 KiB default is safe for
  incremental text deltas but not for Responses streams, which terminate with a
  single `response.completed` frame embedding the whole response (including
  full tool-call arguments). At the default, an ordinary turn failed with
  `provider stream framing or decoding failed: SSE frame exceeded 65536 bytes`.
- **Content-terminal events are not tool-call state** — `ContentStop`,
  `ResponseComplete`, `ResponseIncomplete`, and `Error` describe the *stream*.
  On a text-only reply they carry no `call_id` and no `index`, so the shared
  accumulator's `MissingIdentity` is expected rather than corruption. Those
  events are still forwarded (they flush completed tool calls) but a missing
  identity is tolerated. Genuine `ToolCallStart`/`ArgumentsDelta`/`ToolCallStop`
  keep failing closed on a missing identity.
- **Duplicate terminator** — an Anthropic upstream closes with `message_delta`
  and then `message_stop`, and the shared decoder decodes both to a single
  canonical `ResponseComplete`. The accumulator treats the second terminal event
  as post-terminal corruption, so `SharedStreamDecoder::consume_events` folds
  the duplicate and keeps the first non-empty `finish_reason`.
- **Chat identity repair** — the shared Chat decoder decides "this opens a tool
  call" from the *presence* of `id` or `name`, but OpenCode Go's Chat surface
  encodes an absent field as an **empty string**, not an omitted key: every
  continuation fragment carries `"id": ""` and `"name": ""` beside its
  arguments. Each continuation was therefore decoded as a second `ToolCallStart`
  for a call that already existed, and the turn failed closed as
  `tool call identity conflicts with an active call` or
  `tool call has no stable identity` — a regression against the pre-shared-wire
  parser, which keyed fragments by position in the frame's `tool_calls` array.
  `SharedStreamDecoder::repair_chat_identity` is the Chat-only seam that closes
  it, and it is deliberately narrow:
  - An empty or whitespace-only `call_id`/`name` is read as absent.
  - A `ToolCallStart` left with neither a name nor a call id is a continuation,
    not an opening, and is dropped. Its sibling `ToolCallArgumentsDelta` still
    carries the payload and resolves by `index`.
  - A named opening that arrives with no `id` **and** no `index` gets one
    synthetic identity, reproducing the old positional key without inventing a
    position.
  - A fragment with no identity is attributed to the single in-flight call, and
    only then. With zero or several in flight it is left untouched, so an
    ambiguous multi-call turn still fails closed instead of merging one call's
    arguments into another.

  Other surfaces are untouched and keep failing closed on a missing identity.

**Decoder errors are never collapsed.** `SharedStreamDecoder::push` and the
tool-call accumulation path embed the underlying `eggpool_wire` error in the
`ProviderError` message. Mapping every failure to one opaque string made these
provider bugs undiagnosable in the field — an oversized frame, an early EOF,
and a malformed event all reported identically.

**Catalog qualification.** `Provider::models()` uses the upstream `/models`
response as the availability source but keeps only wire-resolved models
selectable (`opencode_go::qualify_models`); unresolved ids are retained only for
diagnostics via `unresolved_models`. A later shared-profile update makes a new
model selectable with no CodeGG source change, and a previously selectable model
that stops resolving fails locally with an actionable diagnostic instead of
silently switching surfaces.

Guards: `scripts/check_provider_multi_surface_dispatch.py` (6 checks, wired into
`verify.sh quick`, with `--self-test`), plus the extended
`scripts/check_provider_wire_boundary.py`.

### Cross-Layer Trajectory and the Capture Seam (C001)

`tests/agent_loop/opencode_go_connection_trajectory.inc` proves the whole durable path in
one test: persisted `other:opencode_go` connection with a real encrypted
`CredentialStore` secret binding → persisted bounded model catalog →
`session_selection::update_selection` → `durable_selected_runtime_model` →
`ConnectionManager::resolve_with_runtime_reference` with the real
`ProviderConnectionFactory` at the pinned revision → one inference request →
M010's revision-scoped `ProviderConnectionCredentialReporter` → secret-absence
across the database, the protocol DTO, the request, and the credential file.

The shared profile pins the production origin, so observing the request needs a
loopback capture server. The durable seam already has a root-package caller in
`tests/agent_loop/opencode_go_connection_trajectory.inc`;
`captured_catalog_discovery_resolves_only_declared_effort_choices` uses that
factory path to observe model discovery against the captured catalog. The seam
redirects the origin only: the shared profile still owns the discovery path.
That redirection is a **test-only seam**, and it is deliberately narrow:

| Property | How it is enforced |
|---|---|
| Compiled out of production | `#[cfg(any(test, feature = "capture-test-support"))]`. No production target enables it; the root crate enables it through a `[dev-dependencies]` entry, so under resolver 2 it is absent from `cargo build` and from the shipped binary. |
| Not reachable from config/protocol/env/CLI | There is no production setter. Only `ProviderConnectionFactory::with_test_capture_base` and `OpenCodeGoProvider::with_capture_base` exist, both cfg-gated. |
| Origin only | Path, per-surface auth shape, and the surface decision still come from the shared profile, so a captured path is the production path. |
| Instance-scoped | The base lives on one factory instance, so concurrent tests cannot observe each other's origin. |
| Secret handling unchanged | Credential capability policy matches the production arm; no credential value is logged, echoed, or stored in clear. |

Do not widen this seam. A production endpoint override, a config-reachable base
URL, or an environment-variable origin would move endpoint ownership out of the
shared profile and break the M011 invariant.

## Provider Implementations

### Shared wire kernel and provider cutover

`crates/codegg-providers/src/wire.rs` is CodeGG's semantic bridge to the
immutable-pinned `eggpool-wire` crate. It converts `ChatRequest` values to the
kernel's canonical request and maps canonical stream events and completed tool
calls back to `ChatEvent`. The bridge uses a per-stream decoder and bounded
tool-call accumulator; it does not own transport, retries, cancellation, or
credentials.

M001 qualified the bridge without changing production ownership. M002 now
routes native OpenAI, Azure OpenAI, OpenRouter, CodeGG Zen, and the shared
OpenAI-compatible transport through `encode_openai_chat` and
`openai_chat_stream`. Compatible presets and wrappers use the same transport
core. Provider modules still own endpoint construction, credentials, headers,
discovery, HTTP status handling, and cancellation. They do **not** own stream
liveness: no provider surface imposes a per-chunk deadline, and the agent layer
bounds a long stream instead (see Stream liveness above).
OpenAI Chat's current `max_tokens` field is preserved by a closed CodeGG
bridge transform because the shared canonical codec emits
`max_completion_tokens` by default. `scripts/check_provider_wire_cutover.py`
guards the migrated provider modules against restoring a second OpenAI SSE
parser.

M003 routes Anthropic Messages and Gemini GenerateContent through the pinned
shared codecs and stream adapters. `wire.rs` is the sole standard
OpenAI/Anthropic/Gemini grammar and parser bridge. Bedrock Converse and
hosted/stateful Responses retain specialized paths.

`ProviderRequestContext.wire_policy` carries an immutable, conservative
projection of the resolved CodeGG model adapter: canonical tool aliases,
argument aliases, closed reasoning transforms, tool choice, and parallel-tool
constraints. Callers without a projection receive conservative behavior. The
provider crate does not infer model policy from model names.

### Raw wire capture (diagnostics)

The OpenCode Go provider can tee its own wire traffic to a file for
diagnosis. Both captures are opt-in and off unless the environment
variable is set:

- `CODEGG_DIAG_RAW_RESPONSE` — the raw response body, appended as it
  arrives. It is the model's own output.
- `CODEGG_DIAG_RAW_REQUEST` — the encoded request body, appended per
  request. The credential travels in a header and is never in the body, so
  the captured body carries no secret.

The capture exists because the provider had no response diagnostic at all:
a wire-shape question could only be answered by reading the gateway's own
logs. It is a diagnostic seam, not a telemetry surface — nothing reads the
files back, and the agent loop does not consult them.

### Extended-thinking control (`/reasoning`)

Extended thinking is configured in four places, applied in this order —
later wins:

1. `ModelProfileConfig.default_reasoning_effort` /
   `default_thinking_budget` (config).
2. Agent-level `thinking_budget` / `reasoning_effort` (`apply_agent_config`).
3. The daemon-owned, principal-scoped persisted selection
   (`RuntimePreferenceStore.reasoning_selection`).
4. The frontend's `/reasoning` selection, carried per turn on
   `CoreRequest::TurnSubmit.reasoning` (`apply_reasoning_override`).

**The vocabulary is open and provider-scoped** (ADR-0049). The effort
selection is a free-form label, not a level on a closed enum: a vendor label
such as `xhigh`, `max`, `none` or `default` is selectable and is carried
verbatim from the selection to the provider wire. Nothing normalizes,
lower-cases, translates, or folds a label onto a fixed level set. The labels in `codegg_protocol::core::KNOWN_REASONING_EFFORT_LABELS` are a
convenience vocabulary, not an offer source. `reasoning_options` offers an
effort label only when the model's accepted-label record declares it; a
missing or unestablished effort axis offers no effort labels.

The offer's provenance and test link are guarded by
`scripts/check_reasoning_offer_provenance.py`: every declared effort-label
record in the captured OpenCode Go adapters needs a per-record source date
and reference, and the unestablished-axis offer test must remain active. The
guard checks evidence, not the offer policy itself.

**The daemon owns the durable selection.** The effective selection for a turn
is resolved as **explicit turn override ▸ persisted principal preference ▸
agent / model-profile default**. The persisted preference lives in
`runtime_preferences.reasoning_selection` (migration `v84`), is scoped to the
principal derived from transport authority, and is revision-gated: a stale
write fails with `preference_conflict` rather than last-write-wins. It is
resolved at **turn admission**, so it applies to a direct submit, a
session-prompt submit, a queued-prompt delivery (resolved at *delivery* time,
because the model chosen at delivery may differ from the one at enqueue), and
a delegated idle continuation alike.

The per-turn field is **not** frontend-local any more: `TurnSubmit.reasoning`
is the explicit per-turn override, and the daemon's persisted selection
applies whenever that field is absent. `TurnSubmit.reasoning` is still
`#[serde(default)]`, so a client that predates the field still decodes and
inherits the resolved selection.

`ReasoningOverride::Off` clears *both* `reasoning_effort` and
`thinking_budget`, **and** marks the request as an explicit disable
(`ProviderRequestContext::reasoning = ReasoningControl::Disabled`). Clearing the
two selection fields removes any configured selection; the explicit-disable
mark is what carries "off" to the wire. The two are not interchangeable: the
wire encoder reads "no preference" and "explicitly off" as different intents,
and a surface that can express a disable emits one (`thinking:
{"type": "disabled"}` on Anthropic Messages, `reasoning_effort: "none"` on
OpenAI Chat Completions, `reasoning: {"effort": "none"}` on OpenAI Responses,
`generationConfig.thinkingConfig.thinkingBudget: 0` on Gemini
GenerateContent).

Effort and budget are mutually exclusive — the encoder selects the mode from
whichever is present, so leaving both set would silently prefer budget over the
user's choice. `apply_reasoning_choice` clears the other field.

### Model favorites

Model favorites are a separate principal-scoped global preference stored in
`model_favorites` (migration `v105`) by `ModelFavoriteStore` in
`crates/codegg-core/src/approval.rs`. Each entry keys `(connection_id,
model_id, reasoning)` and carries no credential or display name; the
connection display name is resolved from the connection projection when the
picker renders it, and an entry whose model or connection is absent from the
catalog is reported as unavailable rather than substituted. Reads and writes
use `CoreRequest::ModelFavoritesGet` and `ModelFavoritesSet { favorites,
expected_revision }`; a stale revision returns `preference_conflict` and the
picker reloads the daemon's list instead of keeping a guessed one. This is
the same revisioned preference discipline as the extended-thinking selection
above, in its own table rather than `runtime_preferences`.

### Reasoning capability negotiation

Changing the protocol's effort representation is a breaking change, so the
daemon advertises what it accepts and a client consults that advertisement
before sending a non-enumerated label.

`CoreRequest::ReasoningCapabilities` returns
`CoreResponse::ReasoningCapabilities { capabilities }`, carrying
`ReasoningCapabilitiesDto`:

| Field | Meaning |
|---|---|
| `open_label_vocabulary` | the daemon accepts a label outside the known convenience set |
| `known_labels` | the labels the daemon recognises by name, in the fallback ladder order |
| `max_label_bytes` | the largest label the daemon accepts |

The rules are:

- A client that has **not observed** the advertisement sends **no**
  non-enumerated label. `codegg-client`'s `compose_turn_submit` refuses one
  with `ComposerError::ReasoningVocabularyUnsupported` before the request is
  built. The known convenience labels need no advertisement: they are the
  legacy vocabulary every daemon understands.
- A daemon that has **not advertised** the open vocabulary refuses a
  non-enumerated label with a typed error
  (`reasoning_vocabulary_unsupported`), never by silently folding it onto a
  known level and never by failing the daemon. The refusal happens at turn
  admission, before the turn is claimed.

The advertisement and the admission check read the **same** daemon-owned
value, so "advertised" and "accepted" cannot drift apart.
`scripts/check_reasoning_vocabulary_open.py` guards the whole contract: no
closed effort enum may survive, the provider bridge must keep carrying the
label verbatim, and every turn-admission path must resolve the daemon-owned
selection.


### Per-model reasoning capability model (ADR-0050)

The vocabulary is open, so the daemon cannot tell from a label alone
whether the model behind it accepts that label. A **capability record**
answers that: it is a per-model statement of what the model's family
accepts on the reasoning dimensions.

The record (`codegg_config::schema::ReasoningCapabilityRecord`, re-exported
by `codegg_core::model_profile::capability`) carries four **independent**
dimensions, each with its own status in the kernel's vocabulary —
`Supported | Unsupported | Unknown | Mixed | Conflicting`:

| Dimension | Fields | Question it answers |
|---|---|---|
| effort | `effort_status`, `accepted_effort_labels` | Which reasoning-effort labels does the model accept? |
| disable | `disable_status` | May reasoning be turned off at all? |
| budget | `budget_status`, `min_thinking_budget`, `max_thinking_budget` | Is a fixed token budget accepted, and within which bounds? |
| always-reasons | `always_reasons_status`, `always_reasons` | Does the model always reason? |

An **undeclared** dimension is `Unknown`, never `Unsupported`: "nobody has
published a contract for this" is not the same claim as "the model
refuses this". The accepted-label set is an open, provider-scoped string
set — never a fixed enumeration, never a fabricated label, and a depth
label is never converted into a token budget.

**Resolution order.** The effective capability for a model is resolved by
`codegg_core::model_profile::capability::resolve_reasoning_capability` in
the order **operator/config override ▸ adapter baseline ▸ discovery overlay
▸ unknown**:

1. the operator's configuration override
   (`[model_profile.<model>].reasoning_capability`) is authoritative for
   the dimensions it declares and may only **narrow** the compiled
   baseline;
2. the adapter-declared baseline is the compiled, deterministic record
   shipped in `crates/codegg-core/assets/model-adapters/`. A **match**
   may carry its own record, and it **replaces** the adapter's family
   record for the models it names: a match names exact model ids, so its
   record is the narrower claim (see
   [model-adapters.md](model-adapters.md));
3. the discovery overlay (provider catalog metadata) may only narrow — an
   overlay that introduces a label, a bound, or an always-reasons value the
   effective record does not already carry is **rejected in full** and the
   rejection is reported, never silent;
4. the absence of a record is `Unknown`.

The resolution is **read-only**: it never mutates the baseline, the
configuration, or any in-flight turn state. The shipped baseline and the
families deliberately left `Unknown` are documented in
[model-adapters.md](model-adapters.md).

**Admission policy.** The effective capability is applied to the turn's
resolved selection through the kernel's `reasoning_capability_notices_neutral`
and `ReasoningCapabilityPolicy`, and produces exactly one of:

| Outcome | Meaning |
|---|---|
| `Reject` | The selection is refused **locally** with a typed refusal naming the model and the dimension. No provider request is dispatched. |
| `WarnDrop` | The unsupported dimension is dropped and a notice records **what was dropped**. |
| `AllowWithWarning` | The selection proceeds with a recorded uncertainty notice. |
| `Allow` | The selection proceeds unchanged. |

The kernel's default policy is **fail-closed**, but the daemon ships its
own `local_admission_policy()` instead (see
[model-adapters.md](model-adapters.md)). In particular, a stored effort
selection with no accepted-label declaration is dropped with a notice, not
refused; the model's default applies and the turn proceeds.

The kernel's neutral capability type is **status-only**: it carries no
accepted-label list and never validates a label. The accepted-label set
and the budget bounds therefore stay in CodeGG's record, and the kernel
supplies the per-dimension decision.

The check runs at **turn admission**
(`src/core/daemon_turns.rs`, `CoreRequest::TurnSubmit`), after the daemon
has resolved the effective selection (explicit override ▸ persisted
principal preference ▸ agent / model-profile default) and before any
provider request is dispatched. A refusal is a successful protocol
exchange carrying a typed error — `CoreResponse::Error { code:
"reasoning_capability_unsupported", .. }` — not a transport failure.

**The typed codes a frontend has to tell apart.** Four codes coexist, and
they arrive on **two different channels**, which is the distinction that
matters:

| Code | Channel | Meaning | The turn |
|---|---|---|---|
| `reasoning_vocabulary_unsupported` | `CoreResponse::Error` | The daemon has not advertised the open vocabulary, so the label itself is refused. | refused |
| `reasoning_capability_unsupported` | `CoreResponse::Error` | The model's capability record refuses the selection. | refused |
| `reasoning_capability_notice` | `CoreEvent::Error` (session event) | A dimension was dropped; the notice names what was dropped. | proceeds |
| `reasoning_selection_unreadable` | `CoreEvent::Error` (session event) | The persisted selection could not be read, so the agent / model-profile default applies instead. | proceeds |

The two refusals are distinguishable by `CoreResponse::Error.code`, and the
two notices by `CoreEvent::Error.code`; the **channel** separates a refusal
from a notice. A frontend that collapses either pair into a generic
"turn failed" loses the distinction.

A persisted selection that cannot be **read** is not authority, so the turn
continues on the agent / model-profile default — but the loss is reported
rather than silent. A store that cannot be read drops the choice the person
made, and a turn that continued without saying so would hand them a
different model behaviour with no indication that their stored choice was
gone. The notice is **session-scoped**: the daemon's event log delivers a
session-less event to a client only as a global event, and the WS filter
drops a global `CoreEvent::Error`, so a session-less notice would never
reach the client that asked for the turn.

**Which dimensions each surface can express.** A surface that cannot
express a dimension emits **no reasoning field at all**, which is why the
capability record and the surface have to be read together:

| Surface | Effort label | Fixed budget | Explicit disable |
|---|---|---|---|
| OpenAI Chat Completions | `reasoning_effort: "<label>"` | — | `reasoning_effort: "none"` |
| OpenAI Responses | `reasoning: {"effort": "<label>"}` | — | `reasoning: {"effort": "none"}` |
| Anthropic Messages | — | `thinking: {"type": "enabled", "budget_tokens": N}` | `thinking: {"type": "disabled"}` |
| Gemini GenerateContent | — | `generationConfig.thinkingConfig.thinkingBudget: N` | `thinkingBudget: 0` |
| Gemini Interactions | — | — | — |

Two consequences follow. A model whose family is reached over the
**Anthropic-compatible** surface cannot carry an effort label at all, so
an effort selection on such a route produces no reasoning field. A model
record that does not declare a selected effort label also prevents that
label from reaching the provider; under the shipped policy the choice is
dropped with a notice and the turn proceeds on the model's default.

### The frontend option surface (M004)

The capability record is only useful if a frontend can turn it into the
choices it actually offers. `reasoning_options(&Option<ReasoningCapabilityDto>)`
in `crates/codegg-protocol/src/provider.rs` is that derivation, and it is a
**pure function of the capability** — it never consults a provider, a
connection, or the network.

The rules are one per dimension:

- **Effort** — the accepted labels, **in the capability's own order**, so the
  cycle follows the model's ladder rather than a global one.
- **Disable** — offered only when the model permits one.
- **Budget** — offered only when the model accepts one *and* the value is
  inside the capability's bounds.
- **Always-reasons** — a model that always reasons is offered **no** off
  switch, and the command says why instead of appearing broken.

With **no** capability, or with an effort axis that is not established, the
derivation offers no effort label. The model's default remains available,
and `fallback = true` is retained only as a compatibility/provenance marker;
it never carries the known-label vocabulary. A stored effort selection that
the resolved record does not declare is dropped with a notice before a
provider request is built, so the turn proceeds on the model's default.

The result is always a **subset** of what the capability permits. The
derivation can only narrow; it can never widen a model's options.

The capability travels to the frontend on the model DTOs
(`ProviderModelDto.reasoning_capability`, `SelectedModelDto.reasoning_capability`),
declared optional and skipped when absent — so a daemon that publishes no
capability and a client that predates the field interoperate in both
directions, and an absent capability reads as "unknown", never as "no
reasoning".

The **configured** catalog carries it too. `CoreRequest::ModelsRefresh`
answers with `{"models": [...], "capabilities": {"<provider>/<model>": …}}`,
each entry resolved from the model's own string by
`reasoning_capability_dto_for_model`. This is the only path that reaches a
session with **no** stored provider connection: the session-selection
response is connection-scoped, so a capability keyed to it left every
configured model offering no thinking level, even where the compiled
baseline declared the exact ladder.

The frontend's write path is the daemon's: `/reasoning` sends
`CoreRequest::ReasoningPreferenceSet` with the daemon's preference revision as
the compare-and-set, and the local display is updated from the daemon's
**response** rather than from the option the user just picked. A refused write
puts the daemon's last known value back and surfaces the typed refusal.

### Discovery overlay from provider catalog metadata (M005)


The third source in the resolution order above — the **discovery overlay** —
is a provider's *published* thinking-capability contract, retained from the
catalog response rather than discarded by it. It is the narrowest of the
three: it may only **remove** an option the compiled adapter baseline
offers.

**Where it is retained.** `crates/codegg-providers/src/eggpool.rs` parses a
model's catalog entry and looks for a thinking capability at
`eggpool.capabilities.thinking`, `capabilities.thinking`, or `thinking`. Two
shapes are read from that one block: the **flat** runtime capability
(`supported_efforts`, `toggle`, `effort`, `budget`, `budget_tokens_min`,
`budget_tokens_max`) and the **documented** `control_contract` shape, whose
`accepted_efforts` and per-dimension statuses sit one level deeper. The
retained value is an `EggpoolCapabilityOverlay`, carried on the probe summary
in its **own field**.

**It is outside the catalog digest, on purpose.** `digest_models` hashes
`id` and `name` only, and that is load-bearing: the digest *is* the
revision-scoped `catalog_revision` that stored last-used-model preferences
are keyed against and that the revision-scoped `provider_connection_models`
rows hang off. Folding the capability into it would invalidate stored
preferences and split those rows. So the capability has its **own revision**
— a digest over the overlay content alone — and the overlay is additionally
**revision-scoped**: it records the catalog revision it belongs to, so an
overlay from a superseded catalog is recognisable and can be treated as
absent.

**It may only narrow.** The overlay is parsed into the same
`ReasoningCapabilityRecord` the resolution already consumes, and every
dimension it declares is a narrowing of the baseline. An overlay that
introduces a label, a bound, or an always-reasons value the effective record
does not carry is **rejected in full** by
`codegg_core::model_profile::capability::apply_discovery_overlay`, and the
rejection is reported, never silent. The always-reasons property is never
taken from a provider's advertisement: the compiled baseline owns it.

**Its bounds.** The accepted-effort ladder is deduplicated and bounded (≤ 32
labels, ≤ 64 bytes each); the thinking-budget range is bounded and must have
`min ≤ max`. Malformed, oversized, or wrong-typed content degrades to
`Unknown` **for that dimension** and never fails the catalog probe — a
malformed provider response must not break model discovery. An overlay that
declares no dimension at all is absent, and the compiled baseline stands.

**It is replaced atomically.** The overlay is installed by swapping a whole
value under one lock, so a turn never observes a partially updated capability
and the request path cannot mutate an installed overlay.

**A third published shape is read.** Some deployments publish reasoning as a
**capability pair**: `capabilities.reasoning.supported` beside
`capabilities.reasoning.effort`, where `effort` is the ladder **array**
rather than a status, so it cannot go through the status reader at all.
`OVERLAY_REASONING_PATHS` names where that pair lives and
`parse_reasoning_overlay` reads it. Only the effort dimension is declared: a
ladder beside a refusal contradicts itself and declares nothing, and a
support claim with no ladder declares nothing either. The OpenCode Go
gateway publishes this shape on its `/v1/models` — `capabilities.reasoning`
on each model, for example `deepseek-v4.1-flash` = `low, high, max` — so at
a Zen deployment the overlay **does** have a live source. The upstream
`control_contract.accepted_efforts` shape remains unimplemented.

**Where it is installed.** `ModelInfo.reasoning_capability` carries the
record the same `/models` body published for that model, so it needs no
second fetch: `openai_compatible`'s discovery fill it from
`parse_compatible_models_response_with_overlays`, and
`discovered_model_capabilities` narrows each model's compiled baseline with
it before the catalog payload is answered. It can never *establish* a
dimension the effective record leaves `Unknown`, so a deployment publishing
a contract for a model CodeGG has no baseline for still yields nothing —
that is the narrowing rule, not a missing install. A cache hit carries no
record, and the baseline stands.

### Reasoning intent at the wire boundary

`wire.rs` projects CodeGG's request onto the kernel's canonical
`ReasoningIntent`. The projection is lossless over the vocabulary CodeGG owns:

| CodeGG request | canonical `ReasoningIntent` |
|---|---|
| no preference | `ReasoningIntent::default()` — `requested: None` |
| explicit disable | `ReasoningIntent::disabled()` — `requested: Some(false)`, mode `Toggle`, `explicit_disable: true` |
| effort label | mode `Effort`, label carried verbatim |
| fixed budget | mode `FixedBudget`, budget carried verbatim |
| thinking on, no depth | mode `Adaptive` |

The explicit disable is the **kernel's own constructor**, not a literal:
`explicit_disable` is never written as `false` at a construction site, because a
hard-coded `false` is exactly the shape that made "off" unreachable.
`scripts/check_reasoning_intent_fidelity.py` enforces both that and the
absence of a closed CodeGG effort vocabulary in the provider crate.

Which dimensions a surface can express is the kernel's authority, not
CodeGG's. The per-surface encoding is therefore pinned by fixtures rather than
implied by the bridge: for every surface CodeGG uses (OpenAI Chat
Completions, OpenAI Responses, Anthropic Messages, Gemini GenerateContent) and
every intent, the encoded body's reasoning content is asserted — including the
cases where a surface cannot express a dimension and emits **no** reasoning
field at all (an effort label on Anthropic Messages, a budget on the OpenAI
surfaces).

One adapter reads the request's intent directly: the generic
OpenAI-compatible encoder expresses the thinking toggle through
`chat_template_kwargs.enable_thinking`, so an explicit disable has to reach
that field rather than the stripped `reasoning_effort`. It used to compute the
wire value as `request.thinking_budget != Some(0)`, which could never be false —
a zero budget is not a request the kernel accepts — so "off" could not be
expressed there at all.

**Adapter divergence is intentional; OpenScale is the reviewed exception.**
Azure, OpenRouter, and Zen strip the reasoning projection (`azure.rs`,
`openrouter.rs`, `opencode_zen.rs`), with tests asserting the fields are
absent. The generic compatible transport (`openai_compatible.rs`) omits
`temperature`, `top_p`, `max_tokens`, `response_format`, and
`reasoning_effort` for every provider that uses it, because the generic
compatible contract intentionally does not forward generation controls — with
one reviewed exception: the provider ids in
`OPENAI_COMPATIBLE_REASONING_EFFORT_PASSTHROUGH_PROVIDERS` (currently only
`openscale`) keep `reasoning_effort` verbatim, because OpenScale accepts the
field (`none`/`low`/`high`/`max`) and the work-order live proof requires a
max-reasoning request to carry it. The other four fields are still omitted for
OpenScale. A `/reasoning` selection therefore has no effect on the other
providers; this is a wire-shape decision, not a TUI bug, and widening the
exception needs a per-adapter justification.

Because that failure is silent, `ProviderCapabilities` exposes
`strips_reasoning_effort` for the three stripping adapters and the
`OPENAI_COMPATIBLE_STRIPPING_PROVIDERS` family, and the TUI raises a
**warning** instead of an info toast when a reasoning-requesting mode is
selected against one (`App::selected_provider_strips_reasoning`). The flag
lives beside the other per-provider capabilities rather than in a TUI list, so
it cannot drift from the adapters:
`strips_reasoning_effort_matches_real_adapter_behavior` runs each adapter's
`build_body` and asserts the field is actually gone,
`reviewed_passthrough_providers_forward_reasoning_effort_verbatim` asserts the
reviewed ids keep it and are not on the stripping list, and
`strips_reasoning_effort_flag_matches_the_declared_provider_list` pins the
flag to both sets. `false` means "does not strip", never "cannot reason" —
most providers simply pass the field through without declaring anything, so
over-reporting would warn users who are getting what they asked for.

### Anthropic (`anthropic.rs`)

- Base URL: `https://api.anthropic.com` (`setup_catalog::ANTHROPIC_BASE_URL`)
- API version: `2023-06-01`
- Shared Anthropic Messages encoding and SSE decoding through `wire.rs`
- Thinking budget via the canonical reasoning projection
- Models: **no compiled-in list.** `AnthropicProvider::models()` starts from
  an optional `models_override` (the operator-declared additive `models`
  block) and then runs shared discovery; the id is overridable with
  `with_id` / `with_name` / `with_models`.

### OpenAI (`openai.rs`)

- OpenAiConfig: api_key, base_url, provider_id, provider_name,
  requires_org_header, organization, omit_stream_options, tool_choice
- Factory methods: `default_with_key`, `openai`
- Endpoint contract (C001): `base_url` is the versioned API prefix
  (default `https://api.openai.com/v1`). `chat_completions_url()`
  appends exactly one `/chat/completions` after trimming trailing
  slashes, preserving explicitly configured non-default path prefixes.
  Invalid/empty/non-HTTP(S) values fail with `invalid_endpoint` before
  network I/O. Legacy vendor-specific `OpenAiConfig::{groq,xai,mistral,
  cerebras}` helpers are removed; those vendors use the generic
  OpenAI-compatible factories in `additional.rs`.

### Google (`google.rs`)

- Native base: `https://generativelanguage.googleapis.com/v1beta`
  (`GEMINI_NATIVE_BASE`)
- `streamGenerateContent` with SSE
- Shared Gemini GenerateContent encoding and SSE decoding through `wire.rs`
- Tool declarations, function calls/results, images, finish reasons, and usage
  use the shared Gemini surface
- Models: **no compiled-in list** — shared discovery only.

### Azure (`azure.rs`)

- Endpoint: `{endpoint}/openai/deployments/{model}/chat/completions?api-version=2024-10-21`
  (`AZURE_API_VERSION`)
- `api-key` header auth
- Models: **no compiled-in list** — discovery via
  `{endpoint}/openai/models?api-version=…`

### Bedrock (`bedrock.rs`)

- AWS SigV4 signing
- Endpoint: `https://bedrock-runtime.{region}.amazonaws.com/model/{model}/converse-stream`
- Session token support for temp credentials
- Custom SSE for Bedrock event stream format
- Models: **no compiled-in list** — discovery via
  `https://bedrock.{region}.amazonaws.com/foundation-models`

### ChatGPT (`chatgpt.rs`)

Responses-only OAuth adapter for the `chatgpt_oauth` entry. Transport and
`Provider` surface only; request shaping, forbidden-field policy, stream
translation and catalog parsing delegate to the pinned `eggpass-provider`
crate (`REQUEST_POLICY`, `chat_request_to_responses`, `ResponsesToChat`,
`apply_policy`, `normalize_catalogue`). Base URL is
`https://api.openai.com/v1`; authentication is the OAuth bearer credential
with `OAuthBinding` refresh and one 401 retry.

### OpenAI Compatible (`openai_compatible.rs`)

Generic provider. `OpenAiCompatibleConfig` holds `Credential` (not raw API
key). Factory methods: `simple()` (wraps key in `Credential::api_key`),
`simple_with_credential()` (preserves `CredentialKind` and `expires_at`).
Configured `extra_headers` are validated and emitted on chat requests, but may
not collide with transport-owned authentication, content-type, or session
affinity headers. Dynamic model discovery via
`/models`. OpenCode Go explicitly enables a required `x-opencode-session`
affinity policy; it reads only `ChatRequest.context.session_id`, so missing or
invalid context fails before network I/O. Other OpenAI-compatible providers do
not emit this header by default. **OpenCode Go no longer routes through this
provider** — it has its own multi-surface implementation (see Shared Provider
Profile and Multi-Surface Dispatch (M011)).

### Additional Factories (`additional.rs`)

| Function | ID | Base URL | Auth |
|----------|-----|----------|------|
| `create_xai` | xai | https://api.x.ai/v1 | Credential |
| `create_mistral` | mistral | https://api.mistral.ai/v1 | Credential |
| `create_groq` | groq | https://api.groq.com/openai/v1 | Credential |
| `create_deepinfra` | deepinfra | https://api.deepinfra.com/v1/openai | Credential |
| `create_cerebras` | cerebras | https://api.cerebras.ai/v1 | Credential |
| `create_cohere` | cohere | https://api.cohere.ai/compatibility/v1 | Credential |
| `create_together` | together | https://api.together.xyz/v1 | Credential |
| `create_perplexity` | perplexity | https://api.perplexity.ai | Credential |
| `create_venice` | venice | https://api.venice.ai/api/v1 | Credential |
| `create_generalcompute` | generalcompute | https://api.generalcompute.com/v1 | Credential |
| `create_minimax` | minimax | https://api.minimax.io/anthropic | String |
| `create_sap_ai_core` | sap_ai_core | (config-only) | String |
| `create_zenmux` | zenmux | (config-only) | String |
| `create_kilo` | kilo | (config-only) | String |
| `create_vercel_ai_gateway` | vercel_ai_gateway | (config-only) | String |
| `create_opencode_go` | opencode_go | shared-profile-owned (`https://opencode.ai/zen/go/v1`) | Credential |

`create_minimax` takes `String` because the MiniMax endpoint is
Anthropic-compatible and uses a different auth header. `create_xai` builds
an `OpenAiCompatibleConfig` directly (not `simple_with_credential`) so it
can set the `Authorization` auth header explicitly.

**None of these factories carries a compiled-in model seed.** `create_xai`
and `create_minimax` both build with an empty model vector; the rest use
`OpenAiCompatibleProvider::simple` / `simple_with_credential`, which also
starts empty. Every model's list comes from discovery or from an
operator-declared additive `models` block — see "Model discovery authority".

### OpenCode Zen (`opencode_zen.rs`)

- Base URL: `https://opencode.ai/zen/v1`
- Discovery: the shared bounded `/models` discovery path, always attempted
- Embedded models: **none** — see "Model discovery authority" below

## Model discovery authority

CodeGG ships **no per-provider model catalog**. There is no compiled-in
model list anywhere in the providers crate or the frontend, and
`scripts/check_no_hardcoded_models.py` fails the build if one reappears.

Three rules govern the model list:

1. **Discovery is canonical and is always attempted.** A provider's
   models come from its discovery endpoint. The endpoint's method,
   path, query, and whether it is `required` come from the reviewed
   shared profile (`provider_profile::resolved_models_endpoint()`,
   `crates/codegg-providers/src/provider_profile.rs:365`), not from a
   CodeGG-local constant.
2. **Config-declared models are additive only.** A provider's `models`
   block augments what discovery returned; it never replaces it and
   never suppresses the discovery attempt. This is the escape hatch for
   a provider whose endpoint does not serve a catalog.
3. **A failed discovery is reported, never backfilled.** For a profile
   whose models endpoint is `required: true`, a failed discovery
   returns an error and the provider is not considered ready. For an
   optional endpoint it returns an empty catalog, which the callers
   then present truthfully as "this provider has no models available".
   Neither case ever falls back to a built-in list.

Rule 3 is the reason rule 1 exists. When discovery was allowed to fall
back to a compiled-in catalog, a failed or empty discovery presented
fiction as the operator's available models, and `set_models` adopted
`models[0]` from it — which is how a stale `opencode_zen/big-pickle`
placeholder ended up persisted into a tab manifest as the session's
model. A shipped list is also a standing maintenance liability: it goes
stale against the upstream catalog without any signal in the product.

Models that discovery returns are still gated on wire resolution before
being advertised as selectable (`qualify_models` /
`provider_profile::is_wire_resolved`); a model with no reviewed wire
mapping must not be offered, because selecting it fails at request time
with `has no reviewed wire mapping`.

### Discovery caching

`ModelDiscoveryService` persists results to the `cached_models` table
(see [storage.md](storage.md) for the `(id, provider)` identity) and is
used with the same discipline on both sides of the daemon boundary:

1. `initialize()` seeds the in-memory list from the persisted cache.
2. `needs_refresh()` gates the network pass (1-hour TTL).
3. `refresh()` re-queries every registered provider and rewrites the
   cache.

The daemon's `CoreRequest::SnapshotModels` handler follows this sequence
rather than calling `refresh()` unconditionally on a fresh service, which
re-queried every provider on every request and returned `[]` whenever any
of them was slow — leaving the TUI model picker permanently empty.
Standalone mode uses the same sequence in `crates/codegg-cli/src/main.rs`.

## The one-shot inline generation (ADR-0066)

**The audit classification.** `editor_inline_generate` is listed in
`UNINSTRUMENTED_OPERATIONS`, and the reason is that the operation's
capability is read-only: `direct_project` + `file.read`. It mutates no
shared state, and the document's bytes stay untouched until the operator
accepts the answer through the editor's own edit funnel. The provider call
it makes is visible in the existing provider observability, and the
capability denial *is* audited upstream by `authorize_request`, so the
request itself earns no dedicated audit action. This mirrors
`document_read` and `workspace_directory_list`, which share the same
capability and the same shape.

The editor's inline assist issues one bounded generation that is **not** a
turn. It carries no session, admits no tool loop, writes into no
transcript, and consumes neither the session's turn budget nor its
transcript.

**The request.** `CoreRequest::EditorInlineGenerate` carries the project and
workspace identity, the document id and the revision it was asked against,
the insertion anchor, the context extent, the operator's instruction, an
optional model and an optional reasoning override. It carries **no document
text** and no filesystem path: the daemon reads the code context from its
own document replica, bounded by
`MAX_EDITOR_INLINE_CONTEXT_BYTES`. The instruction is bounded by
`MAX_EDITOR_INLINE_INSTRUCTION_BYTES`.

**The model's and the effort's resolution.** The effective selection is
resolved as **explicit request override > persisted principal preference >
agent/model-profile default** — the precedence ADR-0049 and the turn path
already implement. A request that names neither inherits the daemon's stored
selection; a request that names one overrides it **for that request only**
and never mutates the stored selection. The override is admitted against the
model's per-model reasoning capability through the same policy the turn path
uses, so a label the model does not accept is refused rather than translated.

The middle tier is the principal's remembered selection: the runtime
preference row's last-used connection and model, read through the
connection's own provider kind, so a remembered model is addressed through
the provider that can serve it. A row that names no model, names a
connection that is gone, or names a connection that is no longer **Active**
is not authority for a request, so the tier degrades to the configured
default rather than to a guess.

A model the connection cannot serve is **refused, never substituted**. The
refusal carries a typed code, the request does not fall through to a
different provider, and the model is not silently swapped for another one.

**The provider transport context.** The one-shot request carries a canonical
session identity even though it is not a turn: the conversation the client is
attached to, or a stable bounded id derived from the document when the
connection has none. This is not bookkeeping. OpenCode Go refuses a request
with no session context locally, before any network I/O, and that refusal is
indistinguishable from an upstream failure unless the context is supplied. A
provider failure is logged with the provider, the wire model and the error
class; the wire still reports `provider_error`.

**The refusal matrix.** Every refusal is a **stable code**, never a
sentence: the frontend owns the wording, and an unrecognised code degrades
to the code itself. The codes live in `codegg_protocol::core::editor_inline_refusal`.

| Code | Condition |
|---|---|
| `unsupported` | the daemon does not serve the request |
| `unknown_model` | the named model is not in the connection's catalog |
| `model_unavailable` | the named model exists but the connection cannot serve it |
| `reasoning_not_admitted` | the reasoning label is not admitted for that model |
| `instruction_too_large` | the instruction is over its budget |
| `context_too_large` | the document context is over its budget |
| `provider_error` | the provider call failed |
| `empty_generation` | the provider returned nothing usable |
| `timeout` | the provider call exceeded its timeout |
| `document_mismatch` | the document is not the one the request named |
| `document_unavailable` | the daemon holds no readable replica of that document |

The daemon resolves the **provider**, not an entry in a model catalog: a
provider that is not registered is `model_unavailable`, and a model the
provider itself rejects arrives as `provider_error`. `unknown_model` belongs
to the wire contract for a caller that resolves a model against a catalog;
the daemon arm does not emit it.

**Bounded work.** The call runs with `tools: None`, a bounded output
budget, a bounded instruction budget and a bounded timeout. The timeout
covers the **whole** call — opening the stream and draining it — because a
provider that answers promptly and then stalls is exactly the case a
timeout on stream creation alone does not catch. The daemon logs neither the
instruction's surrounding document text nor the generated text.

## Configuration Surface

The provider-owned configuration keys live under `[provider.<id>]` in the
config file (`codegg_config::schema::ProviderConfig`,
`crates/codegg-config/src/schema.rs`):

| Key | Meaning |
|-----|---------|
| `api_key` | Plaintext API key. Legacy path; prefer `auth`. |
| `encrypted_api_key` | Legacy `v2:`-prefixed ciphertext, decrypted by the providers crate during credential resolution. |
| `encrypted` | Legacy flag marking `api_key` as ciphertext. |
| `base_url` | Endpoint override. Honoured only where the setup definition's endpoint policy allows it. |
| `enterprise_url` | Enterprise endpoint override. |
| `set_cache_key` | Whether the provider's results are cache-keyed. |
| `timeout` | `ProviderTimeout` — untagged enum: `Ms(u64)` (one inactivity bound in ms for setup, first event and inter-event idle), `Disabled(bool)` (`true` disables inactivity bounds; `false` selects defaults), or `Phases { setup_ms, first_event_ms, idle_ms, retry_attempts }`. Defaults 1800000 / 1800000 / 1800000 ms and 3 attempts (ceiling 8); every bound must be positive; no field accepts a total deadline (`deny_unknown_fields`). |
| `chunk_timeout` | Retired and inert. It is not a `ProviderConfig` field; a legacy key is ignored on load and reload and is not a working setting. |
| `whitelist` / `blacklist` | Model id filters applied to the discovered catalog. |
| `models` | `HashMap<String, ModelConfig>` — **additive** model declarations (see "Model discovery authority"); never a replacement for discovery. |
| `options` | `HashMap<String, serde_json::Value>` — provider-specific extras. |
| `auth` | Typed `AuthConfig` descriptor. Takes precedence over `api_key` / `encrypted_api_key` during credential resolution. |
| `account_id` | Disambiguates multiple accounts for one provider in the user-level credential store. |

Top-level provider lists:

- `disabled_providers` — a provider id listed here is **not** registered
  at all. This is the opt-out; defining *another* provider in config is
  not. Used alone it removes only the listed ids.
- `enabled_providers` — allowlist over provider ids (built-ins, OAuth entries
  and durable connection kinds). When present, every id not listed is
  skipped; an id in both lists is disabled, so deny wins. Absent means every
  provider id is allowed.

`[model_profile.<model>]` (config-level, not provider-level) carries
`default_reasoning_effort`, `default_thinking_budget`, and the
`orchestration_tier`; see [model-adapters.md](model-adapters.md).

OAuth provider connections have no configuration keys: `/connect` starts the
daemon flow and the resulting access/refresh tokens live only in the encrypted
credential store. `provider.<id>.auth`'s `oauth_device` shape still parses but
does not resolve, and a file declaration does not start an OAuth flow.

The annotated example is `codegg.example.jsonc`; validate it with
`codegg validate --config codegg.example.jsonc`. Several of these keys are
untagged enums (`ProviderTimeout`, `AuthConfig`), whose wrong shape
silently discards the whole file.

## Shared Wire Bridge (`wire.rs`)

The bridge canonicalizes CodeGG `ChatRequest` values and delegates standard
OpenAI Chat, Anthropic Messages, and Gemini GenerateContent request/stream
grammar to the pinned `eggpool-wire` kernel. It owns bounded event projection
and completed tool-call accumulation. Provider modules retain endpoints,
authentication, transport errors, and connection-specific headers. Static
guards prevent local duplicate encoders/parsers from returning.

### Text Tool Repair (`text_tool_parser.rs`)

Bounded repair, not generic prose scanning. Only activates when the model
adapter explicitly sets `text_tool_repair` to `hermes_xml`, `invoke_json`,
or `raw_json_envelope`. Validates against the current tool surface and
argument schema. Unconfigured adapters never scan assistant prose.

## HTTP Client (`provider_core.rs`)

```rust
pub fn create_http_client() -> eggfetch_core::Client {
    // 10s connect, 32 idle per host, 30s idle-pool timeout,
    // explicit ordinary-client redirect following capped at 10 hops.
    // No client-global absolute total: long model streams are bounded by
    // agent-level configurable setup / first-event / idle inactivity bounds
    // (defaults 1800s / 1800s / 1800s) and prompt cancellation.
    // Bounded metadata calls apply `non_streaming_timeout()` (60s total)
    // per request.
}
```

Provider HTTP transport is owned by `eggfetch-core 0.2.0` with the explicit
`http1`, `tls-rustls`, and `json` feature profile. Provider modules retain
request formatting, authentication, status classification, SSE framing,
stream-idle bounds, and cancellation. The transport migration does not
reproduce the previous reqwest client's duration-valued TCP keep-idle setting;
application-level deadlines remain the correctness bound for provider streams.

## Invariants & Gotchas

- **Single resolution path**: `resolve_provider_credential` is the only
  credential resolver. No helper reads `cfg.api_key` directly. Capability
  selection is centralized in `credential_capability_for`; helpers must not
  branch per-provider store lookups. The credential-store fallback documented
  above lives inside this one function, so no registration helper grows its own
  lookup path.
- **Per-provider config independence**: Adding `anthropic` via config does
  NOT suppress `openai` env-var registration. The config-first path
  explicitly registers all 17 built-ins, each resolving its own config and
  then its own conventional env var. Only if the registry is empty after
  all config-based registrations does `register_builtin()` run, and that
  fallback is a redundant safety net rather than the mechanism.
  `disabled_providers` is the opt-out.
- **Registry order is stable**: `ProviderRegistry` uses a `BTreeMap`, so
  `list()` order is deterministic across processes.
- **No compiled-in model catalog**: no provider module, factory, or
  `additional.rs` constructor ships a model seed list. A provider's models
  come from discovery, augmented by an operator-declared additive `models`
  block. `scripts/check_no_hardcoded_models.py` fails the build if a list
  reappears.
- **Secret logging forbidden**: Auth log lines use `ResolvedAuthSource::as_str()`
  (e.g. `env(explicit)`, `config(encrypted)`). Never log secret prefix/suffix.
- **ExternalCommand and config OAuthDevice disabled**: Both
  `AuthResolver::resolve` and `ExternalCommandProvider::fetch` return
  `AuthError::Unsupported`; `AuthConfig::OAuthDevice` returns
  `AuthError::Unsupported`. Provider OAuth connections are created only
  through the daemon `/connect` flow.
- **Provider OAuth protocol and ChatGPT shaping stay upstream**: never
  reimplement PKCE/state validation, device polling, token exchange, refresh
  or revocation, or ChatGPT Responses translation/field filtering locally.
  Use the pinned `eggpass-auth` / `eggpass-provider` APIs; the OAuth setup
  entries are `BearerOnly` and static create is refused with
  `oauth_flow_required`.
- **OAuth flow state is daemon-owned and secret-free at the boundary**:
  snapshots (`ProviderOAuthFlowDto`) carry no tokens, codes, verifier or
  client secrets; callback listeners bind `127.0.0.1:0` on the exact path
  with bounded reads; deletion cancels pending flows and best-effort revokes;
  corrupt stored material reports typed re-auth. Full contract:
  `architecture/auth.md`.
- **ContentPart::Reasoning is skip-serialized**: Never appears on the wire.
- **ToolDefinition.defer_loading**: Annotated only when the selected provider
  surface supports it (currently direct Anthropic Messages); the direct
  OpenAI Chat Completions adapter and unknown gateways receive no marker and
  get the complete policy-authorized definitions.
- **FallbackProvider creates one CircuitBreaker per provider** at
  construction time, not lazily.
- **Semantic model routing is opt-in and provider-neutral**: an exact
  `virtual:<name>` alias selects a compatible model *through the already
  selected connection*; a concrete model bypasses routing entirely.
  Routing never changes durable session or provider-connection selection,
  and there is **no local affinity cache** — `sticky` and `affinity_ttl_s`
  are shared policy fields only. The routing policy is compiled in
  `codegg-core`'s `model_routing` (`compile_model_routers`), which contains
  no provider, session, credential, or inference behavior.

## Testing

```bash
cargo test -p codegg-providers              # all provider tests
cargo test -p codegg-providers -- sse       # SSE parser tests
cargo test -p codegg-providers -- circuit    # circuit breaker tests
cargo test -p codegg-providers -- fallback   # fallback provider tests
cargo test -p codegg-providers --lib -- oauth   # embedded OAuth bindings/adapters
cargo test -p codegg --lib -- oauth             # daemon OAuth flows
cargo test -p codegg-tui --lib -- connect       # /connect flow states
```

The provider crate's unit tests live beside the code (`provider_core.rs`,
`wire.rs`, `setup_catalog.rs`, `provider_profile.rs`, `qualification.rs`,
`discovery.rs`, `auth_types.rs`, `oauth.rs`, `chatgpt.rs`,
`openai_compatible.rs`). Cross-layer coverage lives in the root package's test
families:

```bash
cargo test --test agent_loop -- opencode_go_connection_trajectory
cargo test --test config_provider -- provider_mock
cargo test --test core_daemon -- provider_reconnect_e2e
```

Static guards for this subsystem:

```bash
python3 scripts/check_no_hardcoded_models.py
python3 scripts/check_provider_resilience_ownership.py
python3 scripts/check_provider_wire_boundary.py
python3 scripts/check_provider_wire_cutover.py
python3 scripts/check_provider_multi_surface_dispatch.py
python3 scripts/check_provider_qualification.py
python3 scripts/check_provider_catalog_consistency.py
python3 scripts/check_provider_connection_definition_authority.py
bash scripts/check_provider_connections_m4_coverage.sh
bash scripts/check_provider_connections_tombstone_compat.sh
```

## Model media capability resolution

`MediaCapabilities` is the per-model, per-request record for image, audio, video and document input. Each axis is `Supported`, `Unsupported` or `Unknown`; `Unknown` is not false and, like `Unsupported`, withholds media. `MediaCapabilities::default` is unknown on every axis.

`media_capability::resolve` is the sole precedence function, applied independently to each axis:

1. An explicit `ModelConfig.capabilities` boolean wins: true is supported, false is unsupported, and an absent axis does not override lower sources.
2. The reviewed `CATALOG` entry is next. An exact provider entry takes priority over an any-provider entry; the longest matching model prefix wins within that provider scope.
3. A positive discovered image fact is used only when available. `ModelInfo::image_discovery` maps `supports_vision = true` to `Some(true)`; false becomes no fact and cannot claim unsupported.
4. Otherwise the axis remains unknown.

The turn runtime carries the result on `ProviderWirePolicy.media` in `ProviderRequestContext`. It does not call `Provider::models` during turn admission. The selected model reaches the turn as a record rather than as a catalogue call: `src/core/daemon_turns.rs` reads the durable session selection (`SessionSelectionDto::Selected`) and hands the selected model's row to `crate::agent::turn_runtime::TurnRunInput::selected_model_info`, which `assign_turn_media_capabilities` reads for the discovery fact. A selection is therefore not itself a discovery fact: the fact is present only when the selected row carries a positive vision capability, and a selection without one leaves the axis `Unknown` exactly as an unselected session does.

The reviewed catalog claims image support only for the recorded Anthropic Claude 3/4, OpenAI GPT-4o, Google Gemini, and Bedrock Anthropic Claude 3/4 prefixes. The OpenAI text-davinci prefix is explicitly no-media. Every other registered provider has an unknown fallback entry. Audio, video and document remain unknown in the reviewed catalog; encoder availability does not itself claim a model capability. The request media gate still withholds each part until the resolved per-model `Supported` axis is set.

Tool media reaches providers through the shared media path. `BrowserTool::run`
in `src/browser/tools.rs` returns screenshots as `ToolAttachment` values in
`StructuredToolResult.attachments` (`src/tool/backend.rs`). The attachment is
named `browser-screenshot.png`, uses `image/png`, and is rejected above
`MAX_SCREENSHOT_BYTES` (8 MiB). The browser tool does not select a provider or
mutate provider history itself.

The agent media path in `src/agent/media.rs::prepare_tool_attachments` prepares
each attachment, stores its bytes and metadata through `ContextArtifactStore`,
then adds a shared `ContentPart::Image` only when the resolved image capability
is `Supported`. Disabled artifact storage, invalid input, or an unsupported or
unknown media capability withholds the image and records a text notice; when an
artifact was stored, the notice includes its `ctx://tool/...` handle. Provider
adapters consume the shared content part and own provider-specific encoding.

The screenshot result text omits the browser control endpoint. The endpoint is
private session state in `src/browser/session.rs` and is not a provider
selection input.

## Provider media encoding

`media_bounds::MEDIA_BOUNDS` is the provider-family encoding and per-part ceiling table. Each accepted part is gated by the resolved per-model `ProviderWirePolicy.media` record before serialization. Its effective per-part ceiling is the smaller of the P002 attachment cap (16,777,216 bytes) and the family limit. Gemini additionally checks the sum of inline parts, text and system content against its 20,000,000-byte request budget.

| Family | Image | Document | Audio | Video |
|---|---|---|---|---|
| Anthropic Messages | base64 image, 10,000,000 bytes | PDF, 16,777,216 bytes | refused | refused |
| Bedrock Converse | image block, 5,000,000 bytes | document block, 16,777,216 bytes | refused | refused |
| OpenAI Chat Completions | `image_url`, 16,777,216 bytes | refused | WAV/MP3 `input_audio`, 16,777,216 bytes | refused |
| OpenAI Responses | `input_image`, 16,777,216 bytes | `input_file`, 16,777,216 bytes | WAV/MP3 `input_audio`, 16,777,216 bytes | refused |
| Gemini | `inline_data`, 16,777,216 bytes | `inline_data`, 16,777,216 bytes | `inline_data`, 16,777,216 bytes | `video/*` `inline_data`, 16,777,216 bytes |

OpenAI Chat and Responses audio use the `input_audio` member with base64 `data` and a WAV/MP3 `format`, as described in the [Chat audio guide](https://platform.openai.com/docs/guides/audio/what-modalities-are-supported-by-gpt-4o-audio-preview) and [Responses API reference](https://platform.openai.com/docs/api-reference/responses). A media type or family/kind the encoder cannot represent returns `media_capability_mismatch`; a part over its effective limit returns `media_too_large`. Neither path silently drops a part.

`MediaSource` remains unchanged: audio and documents carry their media type and payload; video remains a document carrying a `video/*` type. The Chat and Responses audio adapters replace internal text markers only after the shared kernel has encoded the rest of the request; Gemini uses its inline-data member. These adapters do not change the canonical media fields.

## Related Docs

- [core.md](core.md) — core facade and transport adapters
- [config.md](config.md) — provider config schema and merging
- [auth.md](auth.md) — auth security policy and credential resolution
- [crypto.md](crypto.md) — encryption of stored credentials
- [resilience.md](resilience.md) — circuit breaker pattern details
- [retry.md](retry.md) — the bounded retry chain the provider turn consumes
- [model-adapters.md](model-adapters.md) — resolved model adapter and wire policy

## Source verification

Verified 2026-12-17 for lax provider inactivity defaults and stream-activity
liveness against `DEFAULT_PROVIDER_SETUP_TIMEOUT_MS`,
`DEFAULT_PROVIDER_FIRST_EVENT_TIMEOUT_MS` and
`DEFAULT_PROVIDER_IDLE_TIMEOUT_MS` in `crates/codegg-config/src/schema.rs`;
`ChatEvent::StreamActivity` in `crates/codegg-providers/src/provider_core.rs`;
`shared_stream` and `normalize_openai_event` in
`crates/codegg-providers/src/wire.rs`; and `stream_once_inner`,
`stream_idle_timeout` and `chat_event_kind` in `src/agent/provider_turn.rs`.
Setup, first-event and idle defaults are 1,800 s each; an activity signal
restarts the active bound without marking visible output or replaying. This
supersedes the 300 s / 300 s / 180 s defaults recorded in the entry below.

Verified 2026-12-17 for canonical stream-error retry against
`crates/codegg-providers/src/wire.rs::{push_event,SharedStreamDecoder}` and
`src/agent/provider_turn.rs::stream_with_retry_inner`; `ProviderError::{retry_disposition,error_class}`
in `crates/codegg-providers/src/error.rs`. Focused wire and provider-turn tests
passed (`canonical_provider_error_event_is_a_retryable_stream_failure`,
`pre_output_stream_error_is_retried_within_attempt_bound`).

Verified 2026-12-16 for provider inference inactivity bounds and retry policy
against `ProviderTimeout`, `ProviderTimeoutPhases` and
`ResolvedProviderTimeout` in `crates/codegg-config/src/schema.rs`;
`provider_timeout_bounds`, `stream_idle_timeout`,
`next_event_with_idle_timeout`, `retry_delay` and `stream_with_retry_inner`
in `src/agent/provider_turn.rs`; `MAX_RETRY_AFTER_HINT`,
`RetryContext::for_provider_inference`, `RetryContext::for_operation` and
`RetryContext::clear_deadline` in
`crates/codegg-providers/src/{error,retry}.rs`; and the retired-key tests in
`crates/codegg-config/src/{paths,watcher}.rs`. Provider inference has no total
deadline; setup/first-event/idle defaults are 300 s / 300 s / 180 s,
configurable; retries are attempt-bounded and Retry-After is honored up to
60 s. This supersedes the 30 s Retry-After clamp and fixed setup/idle
constants recorded in older entries below.

Verified 2026-12-16 for embedded Eggpass OAuth provider connections against
`SetupAuthFlow`, `SetupConstruction::XaiOAuth`, `SetupConstruction::ChatGptOAuth`,
`CHATGPT_OAUTH_ID`, `XAI_OAUTH_ID` and `build_durable_provider` in
`crates/codegg-providers/src/setup_catalog.rs`; `OAuthProviderKind`,
`OAuthBinding`, `StoreOAuthBridge` and the envelope codec in
`crates/codegg-providers/src/oauth.rs`; `ChatGptProvider` and
`build_responses_body` in `crates/codegg-providers/src/chatgpt.rs`;
`Credential.oauth`, `CredentialCapability::BearerOnly`, `put_oauth` and
`load_oauth_credentials` in `crates/codegg-providers/src/auth_types.rs`;
`OAuthFlowRequired`, `create_oauth_connection` and `connection_secret_context`
in `src/core/eggpool.rs`; `OAuthFlowService` in `src/auth/oauth.rs`;
`ProviderOAuthBegin`/`Status`/`Cancel` in
`crates/codegg-protocol/src/{core,provider}.rs`; and the OAuth descriptors in
`crates/codegg-core/src/authorization/policy.rs`. Scope note: live
interactive provider sign-in was not exercised; local stub OAuth servers
verify wiring, redaction, validation and persistence only.

Verified 2026-12-09 for model addressing against `ModelAddress::parse`,
`provider_segment` and `resolve_qualified_model` in
`crates/codegg-core/src/session/qualified_model.rs`;
`resolve_turn_provider`, `resolve_model_select_target` and
`connection_credential_locators` in `src/core/session_selection.rs`;
`ProviderRegistry::register_as`, `ProviderRegistry::get` and
`ProviderRegistry::get_any_of_kind` in
`crates/codegg-providers/src/provider_core.rs`; `EggpoolProvisioner::finalize`
in `src/core/eggpool.rs`; and the refusal sentences against
`pinned_connection_state_message`, `pinned_connection_missing_message` and
`selection_outcome_message` in `src/core/session_selection.rs` with the
`connection_state` and `connection_missing` arms in `src/core/daemon_turns.rs`.

Verified 2026-12-10 for the one-time import against
`import_declarations`, `declaration_for_row`, `declaration_for_import`,
`import_skip_reason`, `write_import_receipt` and `write_file_atomically` in
`src/core/eggpool.rs`; `adopt_config_materialized`, `is_config_materialized`,
`config_materialized_ids` and `materialize_declaration` in
`crates/codegg-core/src/provider_connections.rs`;
`apply_deltas_to_path` and `check_connection_ids` in
`crates/codegg-config/src/config_write.rs`;
`CoreRequest::ProviderConnectionImport`,
`CoreResponse::ProviderConnectionImported` and `is_local_only` in
`crates/codegg-protocol/src/core.rs`; the `provider_connection_import`
descriptor in `crates/codegg-core/src/authorization/policy.rs`; the
`ProviderConnectionImport` arm in `src/core/daemon_providers.rs`; and the
`connections import` command in `crates/codegg-cli/src/main.rs`.

Verified 2026-12-10 for config-declared connection materialization, the
projection revision and the rotation contract against
`ConnectionDeclaration::resolve` in `crates/codegg-config/src/schema.rs`,
`materialize_declaration` and `is_config_materialized` in
`crates/codegg-core/src/provider_connections.rs`, `reconcile_once`,
`declaration_input`, `provider_auth_config`,
`declaration_auth_failure_reason`, `create_connection`, `create_inner`,
`finalize` and `retired_by_replacement` in `src/core/eggpool.rs`, and the
`AuthResolver::resolve` and `CredentialStore::put` contracts in
`crates/codegg-providers/src/auth_types.rs`.

Verified 2026-12-07 for the pinned turn's provider authority against `turn_registry_locators` and `resolve_turn_provider` in `src/core/daemon_turns.rs`, `classify_durable_model_selection` and `connection_credential_locators` in `src/core/session_selection.rs`, and `register_builtin_with_config_connections` in `crates/codegg-providers/src/provider_core.rs`.

Verified 2026-12-04 for media resolution against `MediaCapabilities`, `MediaSupport`, `CATALOG` and `resolve` in `crates/codegg-providers/src/media_capability.rs`; `ProviderWirePolicy` and `ModelInfo::image_discovery` in `crates/codegg-providers/src/provider_core.rs`; `ModelConfig.capabilities` in `crates/codegg-config/src/schema.rs`; and `assign_turn_media_capabilities` in `src/agent/turn_runtime.rs`.

Verified 2026-12-04 for provider media encoding against `MEDIA_BOUNDS`, `effective_media_limit`, `validate_request_media` and `provider_media_bodies_match_stored_golden_fixtures` in `crates/codegg-providers/src/media_bounds.rs`; `encode_openai_chat`, `encode_openai_responses`, `encode_gemini` and `prepare_audio_request` in `crates/codegg-providers/src/wire.rs`; `BedrockProvider::build_body` in `crates/codegg-providers/src/bedrock.rs`; and `GoogleProvider::try_build_body` in `crates/codegg-providers/src/google.rs`.

Verified 2026-12-04 against `reasoning_options` and `ReasoningOptionSet` in
`crates/codegg-protocol/src/provider.rs`, `apply_reasoning_capability_policy`
and `wire_intent` in `crates/codegg-providers/src/capability.rs`, and
`evaluate_reasoning_selection` and `local_admission_policy` in
`crates/codegg-core/src/model_profile/capability.rs`.

Verified 2026-12-06 for the catalog-payload contract, the third overlay
shape and its install against `reasoning_capability_dto_for_model`,
`reasoning_capability_dto_with_overlay` and `discovered_model_capabilities`
in `src/core/session_selection.rs`; the `ModelsRefresh` arm in
`src/core/daemon_turns.rs`; `ModelInfo.reasoning_capability` in
`crates/codegg-providers/src/provider_core.rs`; the discovery fill in
`crates/codegg-providers/src/openai_compatible.rs`;
`OVERLAY_REASONING_PATHS`, `parse_reasoning_overlay`,
`parse_compatible_models_response_with_overlays` and `parse_overlay_labels`
in `crates/codegg-providers/src/eggpool.rs`; and `UpdateModels` in
`crates/codegg-tui/src/runtime/command_dispatch.rs`. The published shape was
read live from `GET /zen/go/v1/models` on `opencode.ai`, whose
`capabilities.reasoning.effort` arrays name the same ladders the compiled
capture records.

Verified 2026-12-04 against `ContentPart` and `ProviderWirePolicy` in
`crates/codegg-providers/src/provider_core.rs`, and `validate_request_media`
and `MEDIA_BOUNDS` in `crates/codegg-providers/src/media_bounds.rs`.

Verified 2026-12-04 for the selected-model discovery fact and its
absence against `SessionSelectionDto` in `crates/codegg-protocol/src/provider.rs`,
the selection read and `crate::provider::ModelInfo` construction in
`src/core/daemon_turns.rs`, `TurnRunInput::selected_model_info` and
`assign_turn_media_capabilities` in `src/agent/turn_runtime.rs`, and
`ModelInfo::image_discovery` in `crates/codegg-providers/src/provider_core.rs`.

Verified 2026-12-04 for the tool-media attachment boundary against
`BrowserTool::run` and `MAX_SCREENSHOT_BYTES` in `src/browser/tools.rs`,
`ToolAttachment` and `StructuredToolResult::attachments` in
`src/tool/backend.rs`, `prepare_tool_attachments` and
`append_withheld_notice` in `src/agent/media.rs`, and `BrowserSession` in
`src/browser/session.rs`.

Verified 2026-10-23 against `crates/codegg-providers/src/provider_core.rs`,
`auth_types.rs`, `error.rs`, `setup_catalog.rs`, `provider_profile.rs`,
`qualification.rs`, `discovery.rs`, `wire.rs`, `fallback.rs`, `circuit.rs`,
`additional.rs`, `anthropic.rs`, `openai.rs`, `google.rs`, `azure.rs`,
`bedrock.rs`, `openai_compatible.rs`, `opencode_zen.rs`, `opencode_go.rs`,
`text_tool_parser.rs`; `crates/codegg-config/src/schema.rs`;
`crates/codegg-core/src/model_routing.rs`; and the provider guard scripts
under `scripts/`.

Corrections made in this pass:
- **Corrected eleven stale `provider_core.rs:line` refs** that had drifted
  further since the 2026-10-06 pass: the trait `89`→`88` and its
  `#[async_trait]` `84`→`83`, `for_provider` `168`→`180`,
  `ProviderWirePolicy` `223`→`249`, `ChatRequest` `238`→`264`,
  `Message` `254`→`280`, `ContentPart` `319`→`345`, `ChatEvent` `366`→`392`,
  `ToolDefinition` `408`→`434`, `ModelInfo` `456`→`482`,
  `ProviderRegistry` `467`→`493`, `EventStream` `68`→`67`. The doc's own
  verification section had recorded the drifted values as "corrected", so
  they were one generation stale.
- **Corrected `ProviderRegistry`'s field type.** The doc showed
  `providers: HashMap<String, Box<dyn Provider>>`; the source uses a
  `BTreeMap`, and the sorted order is load-bearing (it decides which
  provider's models come first, and consumers fall back to `models[0]`).
  Added the rationale.
- **Corrected the `Provider` trait listing.** `discover_models` and `ping`
  have default implementations delegating to `models()`; the doc listed
  them as required trait methods.
- **Removed the four compiled-in model lists** the doc claimed for
  Anthropic, Google, Azure, and Bedrock (e.g. "Hardcoded models:
  claude-sonnet-4-20250514, claude-opus-4-20250514, …"). No such lists
  exist — `grep` for the model ids across the providers crate finds only
  a `responses_api.rs` test fixture. This also contradicted the doc's own
  "Model discovery authority" section and `scripts/check_no_hardcoded_models.py`.
  Replaced with the actual discovery paths and, for Anthropic, the
  `models_override` seed that only an operator's additive `models` block
  populates.
- **Corrected the "Config-Only Providers" claim.** The doc said SAP AI
  Core, Zenmux, Kilo, and Vercel AI Gateway "require explicit
  `provider.<id>` config entries". Their constructors exist in
  `additional.rs` but have **no caller anywhere in the tree** and are in
  neither `builtin_registration_order()` nor the setup catalog, so a
  config entry does not register them. The doc now says so and points at
  the `custom` catalog entry as the real generic path.
- **Corrected the `for_provider` coverage.** The doc's list of
  `for_provider` values ended at OpenAI and then jumped to "any other id
  returns `Self::default()`", omitting the `azure | openrouter |
  opencode_zen` arm that sets `strips_reasoning_effort: true`. Added it
  and the lockstep requirement with the `omit_openai_fields` calls.
- **Added `## Configuration Surface`**, which the doc lacked despite
  owning the whole provider config surface: the 13 `ProviderConfig` keys,
  the `ProviderTimeout` untagged enum and its `Ms(300000)` default,
  `disabled_providers` / `enabled_providers`, and the pointer to
  `codegg.example.jsonc`.
- **Corrected the credential resolution order.** The doc listed the
  user-level `CredentialStore` lookup (step 5) *before* the legacy
  `api_key` / `encrypted_api_key` fields (step 6). In the source the
  typed `auth` arm tries only env → conventional env → inline value →
  encrypted value and then **falls through** to the shared no-auth tail,
  whose order is env override → conventional env → legacy → legacy
  decrypted → store. Legacy therefore precedes the store. The doc now
  shows the four typed steps and the five tail steps separately, and
  names the two *different* store lookups (the resolver's exact-match
  `find_record`, and `resolve_provider_credential`'s count-and-refuse
  fallback).
- **Corrected `resolve_provider_credential`'s parameter list**: the
  parameter is `pins` (a slice of `TurnCredentialPin`), not `pin`, and
  the function now carries its line ref (`:660`).
- **Corrected the setup-catalog count**: the catalog carries **20**
  entries, not 17 — the 17 registration ids plus `eggpool`, `custom`, and
  `azure`.
- **Corrected the `SetupProbeStrategy` mapping.** The doc said "both
  strategies now land on `Unverified` from it". `from_probe` returns
  `Verified` for `CredentialEvidence::Authenticated` + an available
  catalog. Two catalog entries use the authenticated strategy
  (`eggpool`, `custom`); the other 18 use `ProviderCatalog`.
- **Corrected `ProviderProfile::resolved_models_endpoint()`** to
  `provider_profile::resolved_models_endpoint()`
  (`crates/codegg-providers/src/provider_profile.rs:365`) — it is a
  CodeGG free function over the shared registry, not a method on a
  CodeGG-owned `ProviderProfile` type.
- **Added the semantic-model-routing invariant** — the doc described
  model selection and discovery but never said that `virtual:<name>`
  routing is opt-in, exact-alias-only, connection-neutral, and has no
  local affinity cache. Verified against
  `crates/codegg-core/src/model_routing.rs` and
  `codegg_config::schema::VIRTUAL_MODEL_PREFIX`.
- **Added the no-compiled-in-catalog invariant** to *Invariants &
  Gotchas*, cross-referencing the guard.
- **Added the registry-order invariant** (`BTreeMap`, not `HashMap`).
- **Added the `register_builtin_with_config_connections()` entry point**
  and why it exists: without it, a rotation left the live record beside
  the orphan it replaced and the provider vanished from `codegg models`
  with `Provider not found`.
- **Added the setup-catalog coverage statement**: the catalog carries
  **20** entries — the 17 ids in `builtin_registration_order()` plus
  `eggpool`, `custom`, and `azure`, which are reachable through a durable
  connection rather than process-wide registration. A coverage test pins
  the 17 registration ids to the catalog, so a new built-in cannot land
  without a setup disposition.
- **Added the additional-factory note** that `create_xai` builds an
  `OpenAiCompatibleConfig` directly (to set the `Authorization` header)
  rather than via `simple_with_credential`, and that no factory carries a
  model seed.
- **Added the cross-layer test commands** and the full list of provider
  guard scripts.
- **Fixed the `Related Docs` links**, which pointed at bare directory-style
  paths, and added `crypto.md`, `retry.md`, and `model-adapters.md`.

Confirmed correct as written: the 15 env-var providers in
`register_builtin` (`provider_core.rs:632`) and the 17 in
`builtin_registration_order()` (`:726`); the `ProviderCapabilities` field
set and its helper predicates
`can_host_programs()` / `full_hosted_support()`; the `ChatRequest`,
`ProviderRequestContext` (2 fields), `ProviderWirePolicy` (7 fields),
`Message`, `ContentPart`, `ChatEvent`, `ToolDefinition`, and `ModelInfo`
field lists; the `ToolDefinition::to_openai()` / `to_anthropic()` pair;
the `create_http_client()` parameters (10s connect, 32 idle per host, 30s
idle-pool timeout, 10 redirect hops) and the 60s `non_streaming_timeout()`;
the `FallbackProvider` struct and its library-only C003 status; the retry
taxonomy's Permanent/Transient/Conditional sets (including
`from_http_status` mapping 401/403 to `Auth` and 429 to `RateLimit`) and
the 30s `Retry-After` clamp; the `CircuitBreaker` defaults
(`failure_threshold=3`, `timeout_secs=60`, `success_threshold=2`,
`max_half_open_duration=30s`); shared-profile-owned discovery and
`resolved_models_endpoint()`; the discovery TTL (1 hour); the
`cached_models` table; the OpenAI endpoint contract; the Anthropic API
version `2023-06-01`; the Azure `2024-10-21` API version; the Bedrock
`converse-stream` endpoint; the OpenCode Zen base URL and
"embedded models: none"; the `text_tool_repair` profile names; the
`MAX_SSE_FRAME_BYTES = 8 MiB` bound and the `repair_chat_identity` /
`consume_events` seams; the `omit_openai_fields` call sites in
`azure.rs` / `openrouter.rs` / `opencode_zen.rs`; the
`strips_reasoning_effort_*` test names; the M002 provisioning sequence
and its duplicate-guard semantics; the M010 two-axis qualification model
and the v69 `credential_status` migration; the
`ProviderConnectionCredentialReporter` and `connect_success_message`
locations; and the capture seam's
`#[cfg(any(test, feature = "capture-test-support"))]` gate.

Re-checked 2026-12-05 against `ProviderConnectionFactory::with_test_capture_base`
in `crates/codegg-providers/src/connection.rs` and
`captured_catalog_discovery_resolves_only_declared_effort_choices` in
`tests/agent_loop/opencode_go_connection_trajectory.inc` for the root caller,
loopback discovery, and origin-only redirection.

Verified 2026-12-10 for the removal semantics and the delete journal against
`release_session_references`, `delete_permanently`, `purge`, `purge_eligibility`
and `ProviderConnectionState::can_transition_to` in
`crates/codegg-core/src/provider_connections.rs`;
`classify_durable_model_selection` and `pinned_connection_missing_message` in
`src/core/session_selection.rs`; the `ConnectionMissing` arm in
`src/core/daemon_turns.rs`; and `retired_by_replacement` and the reconcile
removal loop in `src/core/eggpool.rs`.

Verified 2026-12-10 for the two stores and the one write against
`apply_definition`, `adopt_config_materialized_in` and
`ProviderConnectionStore::materialize_declaration` in
`crates/codegg-core/src/provider_connections.rs`; `rotate_transaction`,
`declaration_for_rotation` and `write_global_declaration` in
`src/core/eggpool.rs`; `ConnectionDeclaration::resolve` in
`crates/codegg-config/src/schema.rs`; and
`scripts/check_provider_connection_definition_authority.py`.

Verified 2026-12-15 for the catalog entries, `credential_required`, local
endpoint defaults, credentialless declarations, and Authorization omission
against `ProviderDefinition`, `credential_optional`, `setup_definition`, and
`build_durable_provider` in `crates/codegg-providers/src/setup_catalog.rs`;
`normalize_generic`, `declaration_input`, `create_connection`, `create_inner`,
`refresh_inner`, and `rotate_transaction` in `src/core/eggpool.rs`; the
empty-secret request path in `crates/codegg-providers/src/openai_compatible.rs`;
and the optional-credential fallback in `crates/codegg-providers/src/connection.rs`.

Verified 2026-12-16 for durable connection registration, the reviewed OpenScale
reasoning passthrough, and capability truth against `TurnConnectionRoute`,
`TurnCredentialLocator::credential_is_optional`,
`register_builtin_with_config_connections`,
`register_durable_connection_pins`, `register_builtins_with_store`, and
`register_builtin_with_config_for_turn` in
`crates/codegg-providers/src/provider_core.rs`; `connection_route` and
`connection_credential_locator` in `src/core/session_selection.rs`;
`OPENAI_COMPATIBLE_REASONING_EFFORT_PASSTHROUGH_PROVIDERS`,
`forwards_reasoning_effort`, and `try_build_body` in
`crates/codegg-providers/src/openai_compatible.rs`;
`OPENAI_COMPATIBLE_STRIPPING_PROVIDERS` and `ProviderCapabilities::for_provider`
in `provider_core.rs`; and the provider registration tests in
`provider_core.rs` plus the capability tests in `wire.rs`.

Verified 2026-12-16 for model favorites against
`crates/codegg-core/src/approval.rs::ModelFavoriteStore`,
`crates/codegg-core/src/session/schema.rs::migrate_v105`,
`crates/codegg-protocol/src/core.rs::{ModelFavoriteDto,
CoreRequest::ModelFavoritesGet, CoreRequest::ModelFavoritesSet,
CoreResponse::ModelFavorites}`, and `src/core/daemon_ops.rs`.

Checked 2026-12-22 the allowlist contract against `effective_disabled_providers`
and `register_builtin_with_config_for_turn` in
`crates/codegg-providers/src/provider_core.rs`, and the `Config` provider lists
in `crates/codegg-config/src/schema.rs`.

Verified 2026-12-24 against `PromptCacheMode`, `ProviderPromptCacheHints`,
`ProviderCapabilities::for_provider`, `TokenUsage`, and `wire::apply_prompt_cache_hints`
in `crates/codegg-providers/src/{provider_core,wire}.rs`, plus
`src/context/usage_normalize.rs::normalize_from_finish`.
