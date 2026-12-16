---
name: provider-auth
description: LLM provider backends, credential resolution, encrypted store, and resilience in codegg
version: 1.0.0
tags:
  - provider
  - auth
  - credentials
  - resilience
---

# Provider and Auth Guide

Operational guide for changing provider and credential code. The full
contracts live in `architecture/provider.md`, `architecture/auth.md`,
and `architecture/crypto.md`; this skill covers the seams that are easy
to violate.

## Ownership Map

| Layer | Location | Role |
|-------|----------|------|
| Trait + registry | `crates/codegg-providers/src/provider_core.rs` | `Provider` trait, `ProviderRegistry`, `register_builtin`, `register_builtin_with_config`, `credential_capability_for`; derive current provider totals from the registry rather than pinning them here |
| Setup catalog + durable builders | `crates/codegg-providers/src/setup_catalog.rs` | Pre-credential `ProviderDefinition` catalog (endpoint policy, capability, construction/probe strategy); `build_durable_provider` shared by `ProviderConnectionFactory` and the provisioner; Eggpool is a `ProxyPreset`, `custom` the compatible entry |
| Backends | `anthropic.rs`, `openai.rs`, `google.rs`, `openrouter.rs`, `opencode_zen.rs`, `opencode_go.rs`, `provider_profile.rs`, `additional.rs`, `openai_compatible.rs`, `azure.rs`, `vertex.rs`, `bedrock.rs`, `copilot.rs`, `cloudflare.rs`, `gitlab.rs`, `eggpool.rs` | Per-provider request/stream/models mapping; `provider_profile.rs` owns the shared-profile adapter and `opencode_go.rs` the multi-surface dispatch |
| Auth types | `crates/codegg-providers/src/auth_types.rs` | `AuthConfig`, `Credential`, `CredentialKind`, `CredentialCapability`, `CredentialStore`, `AuthResolver`, `AuthError`; `ExternalCommand` unsupported; `Credential.oauth`, `CredentialCapability::BearerOnly`, `put_oauth`/`load_oauth_credentials`/`oauth_host_id` |
| Embedded OAuth bindings + ChatGPT adapter | `crates/codegg-providers/src/oauth.rs`, `crates/codegg-providers/src/chatgpt.rs` | `OAuthProviderKind`, `OAuthBinding` (shared `TokenManager`), `StoreOAuthBridge`, envelope codec; `ChatGptProvider` (Responses-only around `eggpass-provider` `REQUEST_POLICY`, `chat_request_to_responses`, `ResponsesToChat`, `normalize_catalogue`); upstream `eggpass-auth`/`eggpass-provider` pinned in `Cargo.toml` |
| Daemon OAuth flows | `src/auth/oauth.rs`, `src/core/daemon_providers.rs`, `src/core/eggpool.rs` | `OAuthFlowService` (start/status/cancel/cancel_pending_for_provider/revoke_credentials), loopback listener `127.0.0.1:0` exact callback path, `ProviderOAuthBegin`/`Status`/`Cancel`, `create_oauth_connection`, deletion cancel+revoke |
| Auth CLI | `src/auth/cli.rs`, `src/auth/mod.rs` | `codegg auth set-key/status/logout`; the clap `AuthSubcommand` enum lives in `crates/codegg-cli/src/main.rs`, the handlers are `AuthCli` (`status`/`set_key`/`logout`); `src/auth` re-exports providers types |
| Crypto | `crates/codegg-providers/src/crypto.rs`, `codegg_config::encryption` | AES-256-GCM + Argon2id; master key via `get_master_key()` (`CODEGG_MASTER_KEY`) |
| Resilience | `circuit.rs`, `fallback.rs`, `cache.rs`, `discovery.rs`, `provider_profile.rs` | `CircuitBreaker`, `FallbackProvider`, response cache, SQLite discovery cache, profile-driven models endpoint. **No shipped model catalog** — `models.rs`/`catalog.rs` were removed; see `architecture/provider.md` "Model discovery authority" |
| Streaming | `wire.rs`, `responses_api.rs`, `text_tool_parser.rs` | Shared `eggpool-wire` kernel bridge (canonical request encode + stream decode), Responses API adapter, bounded textual tool-call repair |
| Media encoding | `crates/codegg-providers/src/media_bounds.rs`, `wire.rs`, `bedrock.rs`, `google.rs` | Family media bounds and validation, canonical request mapping, provider-family media codecs |
| Connection qualification | `crates/codegg-providers/src/qualification.rs`, `src/core/provider_qualification.rs`, `src/agent/provider_qualification.rs` | `CatalogOutcome` (transport/catalog axis) vs `CredentialVerification` (credential axis); `SetupProbeStrategy::credential_evidence()`; revision-scoped inference-feedback writer |

## Hard Rules

1. **Three registration entry points, one implementation.** `register_builtin`
   (`provider_core.rs`) is the pure env-var sweep
   (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, …); `register_builtin_with_config`
   is the non-turn production path and explicitly calls
   `register_config_provider`/`register_api_key_provider`/`register_credential_provider`
   for every built-in
   (`builtin_registration_order()`). Each resolves that provider's own config entry first, then its
   conventional env var. **Declaring one provider in config does NOT disable
   env-var auto-registration for the others** — resolution is per-provider
   and independent. The trailing
   `if registry.list().is_empty() { register_builtin(registry) }`
   is a redundant safety net that only fires when config-based registration
   produced zero results; do not treat it as the mechanism that supplies the
   other providers, and do not "fix" registration by registering ad hoc.
   `register_builtin_with_config_for_turn` is the **turn** entry point: same
   pass, plus the connection pin and a typed error for an unresolvable
   credential (rule 4a). `register_builtin_with_config_connections` is the
   **process-wide** entry point (`codegg exec`, `codegg models`, `/models`,
   the pickers): it pins *every* provider with exactly one `Active` connection
   carrying a secret binding, via
   `session_selection::connection_credential_locators`, because those surfaces
   have no session and no turn and would otherwise refuse any provider whose
   rotation left an orphan record. Both delegate to
   `register_builtins_with_store(registry, config, store, pins)`, which every
   other entry point shares — add a built-in through the three helpers, never
   a fourth path, so a new provider inherits the pin automatically.
   Exact totals are `builtin_registration_order()` / the catalog, not this
   contract.
2. **`ExternalCommand` auth is unsupported.** Never add it as a production
   credential source.
3. **Never log secrets.** `codegg auth status` never prints stored secrets;
   redaction is load-bearing. API-key and stored-key flows are the
   documented production paths; other typed modes are schema-only until
   runtime-complete.
4. **Single credential resolution path.** Env → config inline → encrypted
   config → user store → legacy fields via `AuthResolver`, then the
   provider-id store fallback. No parallel lookup chains.
4a. **A turn authenticates with its connection's credential, and nothing
   else.** The store is unsorted, so a first-match pick authenticates with
   whatever was stored first — the key a rotation replaced.
   A turn bound to a durable connection therefore resolves that connection's
   `secret_binding` account by **exact** `(provider_ref, account_ref)` and
   pins it, ahead of config, env, and the store. Plumb the locator through
   `TurnRunInput::credential_locator` (never plaintext) and build the turn's
   registry with `register_builtin_with_config_for_turn`. The registry
   `provider_id` comes from **the same pinned row** — one connection, one
   authority — and is never re-resolved from the client-supplied model
   string: a second connection of one kind makes that ambiguous
   (`ambiguous_provider`) and stops every turn for a session that already
   chose. The client string is still resolved for **existence** — an unknown
   provider keeps its own code, an ambiguous kind is not a refusal — and the
   process-wide paths keep the exactly-one rule unchanged.
   With no connection, several usable records are
   `AuthError::AmbiguousCredential` / `TurnCredentialError::Ambiguous`, naming
   every candidate account; one record is unchanged; expired records are not
   candidates. A bound-but-missing record is a hard
   `TurnCredentialError::Missing`, never a fallback to another record.
   Never add a "pick the first/most recent record" shortcut, and never let a
   turn fall back to `register_builtin_with_config`.
4c. **Every persisted catalog is wire-qualified.** Provision discovers through
   `Provider::models()` (already filtered by `qualify_models`); refresh and
   rotate discover through the provider-neutral `CompatibleProbe` and must
   apply `qualify_routable_models` themselves. An unqualified catalog
   advertises models that fail closed at `wire_unresolved` before any request
   is built, and alphabetical order puts the worst offenders first — on OpenCode
   Go, `cat-jam-free` sorts first with no reviewed mapping, so the very first
   row a user lands on could never work. Scope the filter to providers
   `shared_provider_id` adapts; leave every other upstream untouched. Digest
   the *stored* rows so "catalog changed" means what a user can select changed.
4b. **Setup catalog owns onboarding metadata.** New built-in providers need
   a `setup_catalog` definition (explicit connectable disposition) plus a
   durable-builder arm — never a second name list, and never a fake
   API-key coercion for OAuth/signing/multi-field auth. The
   `catalog_covers_builtin_registration_order_with_explicit_disposition`
   test enforces this. OAuth entries carry `SetupAuthFlow::OAuthDevice`
   (x.ai) or `OAuthLoopback` (ChatGPT), `CredentialCapability::BearerOnly`,
   fixed base URLs and `SetupConstruction::{XaiOAuth,ChatGptOAuth}`; the DTO
   exposes `auth_flow` and the TUI derives the flow from it, never from
   provider ids.
4b-1. **OAuth follows the pinned upstream crates, not a local rewrite.**
   `eggpass-auth`/`eggpass-provider` own PKCE/state, device polling, token
   exchange/refresh/revocation and ChatGPT Responses shaping; call their APIs,
   never a parallel implementation. `src/auth/oauth.rs` owns daemon flow state,
   the `127.0.0.1:0` loopback listener, cancellation/expiry, `Drop` cleanup
   and `create_oauth_connection`; static create for an OAuth entry returns
   `oauth_flow_required`. Flow DTOs carry no tokens/codes/verifiers/client
   secrets; `CredentialStore::put_oauth` is additive (`encrypted_oauth` +
   host id), static records stay unchanged, and refreshable OAuth records never
   fail as `Expired`. Full contract: `architecture/auth.md` and
   `architecture/provider.md`.
4d. **Declared connection auth is a reconcile-time projection.**
   `reconcile_once` resolves declarations in the global layer with
   `LOCAL_OWNER_PRINCIPAL_ID` and routes auth through `AuthResolver`. Persist a
   resolved non-empty credential in `CredentialStore`, writing only when
   changed, then bind it. Enabled unresolved rows stay unbound
   `CredentialMissing` (`Disabled` stays disabled); retract a config-materialized
   binding when auth changes or stops resolving. A rotated connection is retired
   in place: its row, lifecycle row, tombstone, audit history and repointed
   sessions are kept, its declaration leaves the file, and the audit pair
   `replace:superseded` without `transition:tombstoned` is what keeps the
   reconcile pass from purging it. Never add turn-time config reads
   or parallel env/decryption paths; full contract: `architecture/provider.md`.
4e. **The import is an explicit command, never a startup side effect.**
   `codegg connections import [--dry-run]` sends `CoreRequest::ProviderConnectionImport`,
   and the daemon owns both the rows and the file. A candidate is a row with no
   `config:materialized` event whose state is `active` or `credential_missing`; a
   declaration already in the file wins and the row is adopted, and a vanished
   declaration is a removal, never an import. The ownership marker is written
   after the file, never before, and every declaration lands in one atomic
   multi-delta write. A dry run writes nothing at all. Never turn this into a
   daemon-startup rewrite: an automatic edit of the user's configuration file is
   the silent escalation C001 exists to stop.
4f. **A rotation writes the declaration, then projects the row.** The file
   is the authority for a connection's definition, so a rotation that changed
   only the row would be undone by the next reconcile. `rotate_transaction`
   resolves the declaration it commits with `ConnectionDeclaration::resolve`,
   writes it through the configuration write authority, and projects the row
   through `apply_definition`, the one write of the definition columns. A
   declaration the file would refuse is a refusal (`declaration_invalid`), and
   the ownership marker is written after the file, never before. Full
   contract: `architecture/provider.md`.
5. **MCP OAuth stays separate from `CredentialStore`.** A `TokenSet` is a
   server-scoped multi-field lifecycle (access/refresh/expiry/type/scope)
   with its own versioned whole-store envelope; it reuses only the
   canonical master key + crypto, plus a decrypt-only `CODEGG_ENC_v1`
   reader.
6. **Semantic routing validates against the selected connection.** See the
   `agent` skill; provider selection itself is durable
   session/connection state, not a routing decision.
6b. **Deletion removes the row, through the provisioner.** `d` in
   `/connections` is `ProviderConnectionStore::delete_permanently` via
   `ProviderConnectionProvisioner::delete`: tombstone, then purge, then drop
   the credential binding. Never implement a new removal path directly on the
   store — the provisioner is where credential cleanup lives, and a
   store-only delete orphans the credential with no row left to reference it.
   A `Blocked` outcome must be reported with its concrete blockers and must
   leave the tombstone so `p` can finish; `purge` stays revision-checked and
   transactional.
6b-1. **Session references never block a delete; the session's pin survives
   it.** `delete_permanently` calls `release_session_references` first, which
   drops the matching `selected_session` reference rows. A session pinned to a
   connection is history, not a live handle, and treating it as a blocker makes
   a connection permanently undeletable with no operator action that can clear
   it. Only `active_runtime` and `provisioning_operation` describe in-flight
   work and must still block; do not widen the release to those. The removal
   does **not** clear `session.provider_connection_id`: the pin stays, the row
   behind it is gone, and the turn refuses with `connection_missing` rather
   than falling back to the ambient store. Only an explicit re-selection clears
   the pin.
6c. **Rotation prunes only what it can prove is dead.**
   `prune_superseded_credential` removes a rotation's own superseded record,
   and only when no other `provider_connections` row shares its
   `(secret_provider_ref, secret_account_ref)`; a shared record is kept and
   warned about, and a failed reference read counts as "still referenced" so a
   storage error can never authorize a deletion. Never sweep records a
   rotation did not produce — a hand-added key, or an orphan from an older
   build, is not attributable and is surfaced through the ambiguity error
   instead. Any new credential-deletion path belongs in the provisioner and
   behind the same reference check.
7. **Catalog discovery is never credential verification.** A successful
   `Provider::models()` call proves only that the catalog is usable — several
   built-ins return local/static arrays with no network I/O, generic
   compatible discovery falls back rather than proving auth, and some
   provider `/models` endpoints are publicly readable (the real OpenCode Go
   gateway answers `200` to `GET /models` with *no* `Authorization` header at
   all). `CredentialVerification::from_probe` is the only place a **catalog
   probe** may derive a verdict, and every strategy now lands on `Unverified`
   from it.
   **Only a real completion produces `Verified`.** `CompatibleCredentialProbe`
   is the sole promotion path: it spends one bounded completion
   (`max_tokens = 1`, ~10s, reusing the caller's cancellation token) against a
   model the probe already discovered, building the request for the surface the
   shared profile resolved for that model rather than hardcoding Chat. A typed
   401/403 fails the probe so a dead key can never be committed; an empty
   catalog, an unresolved wire mapping, a timeout, a cancellation, or any
   non-authentication status yields `Unverified`. Never derive a verdict from a probe result, a model count, or a
   `healthy` health row.
   `scripts/check_provider_qualification.py` enforces the naming and the
   typed write path.
8. **Credential verdicts are revision-scoped and monotonic in safety.** The
   only durable credential evidence is an authenticated request on the exact
   connection revision; transient failures write nothing, and a verdict for a
   rotated-away revision must be discarded rather than applied to the new
   credential.
9. **An unresolved wire mapping is not an authentication failure.** When a
   model has no reviewed model-to-wire hint in the shared provider profile,
   resolution fails closed with a local, zero-network error. Never default such
   a model to Chat Completions, never infer a surface from a model prefix or
   family, and never label the failure `auth` — that would corrupt the M010
   credential axis, which real 401/403 inference feedback owns.
10. **Per-surface credential headers are owned by the resolved surface.**
    Chat and Responses send `Authorization: Bearer …`; Messages sends
    `x-api-key`. A surface never receives the other's credential header, and
    profile-supplied static headers may not collide with the transport-owned
    credential, session, or content-type headers.
11. **The reasoning label is open, provider-scoped, and verbatim.** The
    effort selection is a free-form label, not a level on a closed enum: a
    vendor label (`xhigh`, `max`, `none`, `default`) is legitimate and reaches
    the wire unchanged. Never normalize, lower-case, translate, or fold a
    label onto a fixed level set — folding `xhigh` into `high` silently
    changes what the model is asked to do. The four labels in
    `codegg_protocol::core::KNOWN_REASONING_EFFORT_LABELS` are a convenience
    set for the frontend's fallback cycling order only, not an accepted value
    set. `scripts/check_reasoning_vocabulary_open.py` guards this, and
    `scripts/check_reasoning_intent_fidelity.py` guards the bridge: no
    `explicit_disable: false` literal and no closed effort enum in the
    provider crate. The daemon owns the durable selection and resolves it at
    turn admission as **explicit turn override ▸ persisted principal
    preference ▸ agent / model-profile default**; a daemon that has not
    advertised the open vocabulary refuses a non-enumerated label with a
    typed error rather than mis-decoding it.
12. **A reasoning selection the model cannot accept is refused locally, not
    forwarded.** The open vocabulary says a label may be *sent*; it says
    nothing about whether the model behind it accepts that label. The
    per-model capability record answers that, and it has four independent
    dimensions — the accepted effort labels, whether reasoning can be
    disabled, whether a fixed thinking budget is accepted (and its bounds),
    and whether the model always reasons — each with a kernel status
    (`Supported | Unsupported | Unknown | Mixed | Conflicting`). An **undeclared** dimension is `Unknown`, never
    `Unsupported`: "nobody published a contract for this" is not "the model
    refuses this". Never fabricate a label, never turn
    a depth label into a token budget, and never mark a dimension
    `Unsupported` because it is simply unknown. The effective capability is
    resolved in the order **operator/config override ▸ adapter baseline ▸
    discovery overlay ▸ unknown**, and every source may only **narrow**: the
    merged set is the intersection of the declared sets,
    and an overlay that introduces a label, a bound, or an always-reasons
    value the effective record does not carry is rejected in full and reported. `local_admission_policy` disposes as
    `unsupported → WarnDrop`, `mixed → WarnDrop`, `unknown → Allow`: an
    unestablished dimension is forwarded, because no contract is not
    evidence of refusal, and a dropped one is recorded as a notice — a
    silently dropped dimension is the defect this contract removes. The kernel's
    neutral capability type is status-only: it never validates a label, so
    the accepted-label set stays in CodeGG's record. Publish it on **every**
    surface that lists models: the selection response is connection-scoped,
    so a capability carried only there reaches no session on a configured
    provider and the picker offers no level; `ModelInfo` carries it too.
13. **Media encoding is not model capability.** `media_bounds::validate_request_media`
    checks resolved `ProviderWirePolicy.media` and family limits before serialization;
    per-part limits are min(P002 cap, family cap). Video remains a `video/*` document.
    Unsupported kinds return typed errors, never silent drops. The matrix and limits
    live in `architecture/provider.md` under *Provider media encoding*.

## Model addressing and the registration key

- A model string names exactly one connection. `KIND:NAME/MODEL` is the named
  form; `KIND/MODEL` and `other:ID/MODEL` keep their legacy meaning. The
  grammar and its store-backed resolver live in
  `crates/codegg-core/src/session/qualified_model.rs` (`ModelAddress::parse`,
  `resolve_qualified_model`). A surface that accepts a model string calls that
  resolver; do not add a second split of your own.
- `ProviderRegistry` keys on a **registration key**, not `Provider::id()`: the
  bare kind for a single active connection, `KIND:NAME` when a kind has
  several. `get` refuses an ambiguous `id()` scan on purpose, because the
  credential lives inside each instance. Use `get_any_of_kind` only where the
  provider is not used to build a request.
- `connection_credential_locators` emits one locator per active connection.
  Dropping a kind because it has more than one connection is the defect this
  line repaired; never restore it.
- A rotation under an existing name re-points the pinned sessions inside
  `EggpoolProvisioner::finalize`, in the transaction that publishes the
  replacement. Never re-point a pin outside it, and never substitute a
  sibling connection for a refused pin.

Full contract: `architecture/provider.md`.

## Static Guards

```bash
bash scripts/check_provider_connections_m4_coverage.sh      # connection lifecycle coverage
bash scripts/check_provider_connections_tombstone_compat.sh  # tombstone compat
python3 scripts/check_provider_connection_definition_authority.py  # one write of the definition columns
python3 scripts/check_provider_qualification.py             # catalog != credential verification
python3 scripts/check_provider_wire_boundary.py             # only neutral eggpool contracts
python3 scripts/check_provider_multi_surface_dispatch.py    # one surface per request, fails closed
python3 scripts/check_reasoning_intent_fidelity.py         # the bridge keeps every reasoning mode
python3 scripts/check_reasoning_vocabulary_open.py         # open label vocabulary + daemon-owned selection
python3 scripts/check_model_profile_capability_mirror.py  # the runtime profile and the build.rs mirror agree
```

## Testing

```bash
cargo test -p codegg-providers
cargo test -p codegg --lib core::eggpool::tests   # qualification semantics
cargo test -p codegg --test agent_loop -- opencode_go_connection_trajectory  # durable -> wire end to end
codegg providers          # against real config, not a static list
codegg models -p openai
```

The root package's integration tests are **families** — one cargo executable
per subject area, under `tests/<family>/`. `cargo test --test <member>` names
no target and selects zero tests. The OpenCode Go trajectory is in the
`agent_loop` family: `cargo test --test agent_loop --
opencode_go_connection_trajectory`.

The cross-layer trajectory redirects the OpenCode Go **origin** onto a loopback
capture server so a real inference request can be observed, behind the
`codegg-providers` `capture-test-support` feature that the root crate enables
through a **dev-dependency only**. If you touch endpoint ownership, keep it
that way: path, per-surface auth shape, and the surface decision must still
come from the shared provider profile. Never add a config- or env-reachable
endpoint override to make a test pass.

## See Also

- `architecture/provider.md`, `architecture/auth.md`, `architecture/crypto.md`
- `architecture/model-adapters.md` — the per-model capability record, the
  shipped baseline, and the merge and resolution rules
- `.opencode/skills/agent/SKILL.md` — per-turn provider object + semantic router bounds
- `.opencode/skills/core/SKILL.md` — provider/model selection helpers on the core facade
- `.opencode/skills/session-storage/SKILL.md` — the durable, principal-scoped
  reasoning selection (`runtime_preferences.reasoning_selection`)

## Source verification

Verified 2026-12-16: setup-catalog OAuth entries/flow fields (`crates/codegg-providers/src/{setup_catalog,oauth,chatgpt,auth_types}.rs`), daemon flows (`src/auth/oauth.rs`, `src/core/{daemon_providers,eggpool}.rs`), protocol DTOs/policy (`crates/codegg-protocol/src/provider.rs`, `crates/codegg-core/src/authorization/policy.rs`), connection/rotation/import contracts (`src/core/eggpool.rs`, `crates/codegg-core/src/{provider_connections.rs,session/qualified_model.rs}`, `src/core/{session_selection,daemon_turns}.rs`, `crates/codegg-providers/src/provider_core.rs`); live interactive OAuth sign-in not exercised.
