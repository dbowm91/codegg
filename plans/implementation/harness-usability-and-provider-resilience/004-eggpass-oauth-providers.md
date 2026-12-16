# Harness Usability and Provider Resilience Milestone 004 — Eggpass OAuth providers

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/004-status.md`

Repository baseline: `work/workorder2-20261215` at `7d6ecfe39`

Source roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#11-daemon-owned-provider-connections-and-eggpool`
- `plans/000-long-term-specification.md#27-security-requirements`

Applicable ADRs:

- `plans/adrs/ADR-0094-embedded-eggpass-oauth-provider-connections.md`

Primary class: capability

## 1. Objective

Add native `/connect` OAuth connections for x.ai and ChatGPT using embedded `eggpass-auth 0.1.2`
protocol primitives, daemon-owned flow state and credential persistence, plus x.ai Chat Completions
and ChatGPT Responses-only streaming adapters, without exposing tokens anywhere.

## 2. Why this milestone is ready

`eggpass-auth 0.1.2` is published (MIT, edition 2024, rust-version 1.89) with x.ai/OpenAI
configs, authorization-code and device primitives, token refresh, `TokenManager` and a host
`CredentialStore` trait. Milestone 003 establishes the setup-catalog descriptor shape and the
existing connection storage/authority boundary is stable. ADR-0094 selects embedding.

## 3. Current implementation evidence

- `src/auth/oauth.rs` is scaffolding returning Unsupported; `AuthConfig::OAuthDevice` is rejected
  in `crates/codegg-providers/src/auth_types.rs`. No provider OAuth flow, callback listener or
  token store exists.
- Setup catalog and `/connect` live in `crates/codegg-providers/src/setup_catalog.rs`,
  `src/core/daemon_providers.rs`, `crates/codegg-tui/src/components/dialogs/connect.rs` and
  `commands/provider_connections.rs`; daemon connection creation/deletion lives in
  `src/core/eggpool.rs` and credential storage follows the existing secret boundary.
- Eggpass upstream facts: x.ai device flow issuer `https://auth.x.ai` with public client id,
  scopes including `offline_access`/`api:access`, base `https://api.x.ai/v1` Chat Completions.
  ChatGPT browser authorization-code flow issuer `https://auth.openai.com`, entry client id
  `dynamic_agent_client` with client id returned in callback stored/reused, resource
  `https://api.openai.com/v1`, scopes include `openid profile email offline_access
  resource.invoke chatgpt.tokens.use.direct`, stable host id `urn:uuid:<uuidv4>`, Responses-only
  with forced `stream:true`/`store:false`, input array required, and a known forbidden request
  field set including `background, conversation, max_tool_calls, metadata, moderation,
  multi_agent, prompt, prompt_cache_retention, safety_identifier, temperature, top_logprobs, top_p,
  truncation, user` (not `max_output_tokens`).
- `eggpass-auth` depends on `eggfetch-core 0.4.1` while the workspace pins `eggfetch-core 0.2.2`;
  Cargo may build both semver-incompatible versions. Guards:
  `check_provider_catalog_consistency.py`, `check_provider_qualification.py`,
  `check_provider_wire_boundary.py`, `check_provider_connection_definition_authority.py`.

## 4. Invariants that must not regress

- Tokens, refresh tokens, client secrets and authorization codes never appear in DTOs, logs,
  errors, rendered surfaces or committed files.
- OAuth flow state, loopback listener and credential persistence are daemon-owned; frontend sees
  only flow status and authorization URL/code instructions.
- Existing API-key/bearer/local connections are unchanged.
- Callback listeners bind localhost only and state/PKCE validation remains enforced; flows are
  cancellable and cleaned up.
- ChatGPT request shaping and x.ai endpoint behavior stay faithful to the proven constraints.

## 5. Scope

### In scope

- Dependency on `eggpass-auth 0.1.2` (with coexistence check for `eggfetch-core`).
- Daemon OAuth flow service: begin/status/complete/cancel for ChatGPT authorization-code+loopback
  and x.ai device flow; persistence of tokens/refresh state/client id/host id.
- Setup catalog/`/connect` entries for x.ai and ChatGPT OAuth; refresh and auth-required errors.
- Adapters: x.ai Chat Completions at `https://api.x.ai/v1`; ChatGPT Responses-only adapter at
  `https://api.openai.com/v1` with field filtering, forced streaming, `store:false` and input
  array; model catalog parsing as needed.
- Cleanup/revocation on connection deletion.

### Explicitly out of scope

- Other OAuth providers; running the local eggpass proxy as an upstream; reading eggpass account
  state from `~/.config/eggpass`.
- Automated completion of interactive provider consent in unattended tests.

## 6. Required production changes

### Core/domain

- Add an OAuth provider kind/auth source distinct from API key/bearer/endpoint-only; descriptors for
  x.ai OAuth and ChatGPT OAuth in the setup catalog with base URLs, default models/model discovery
  expectations and auth requirements.

### Storage and migrations

- Persist OAuth credential material (access/refresh tokens, expiry, token type, provider-specific
  client id/host id) through the existing secret store/credential boundary keyed to connection id;
  add only additive optional records/fields. Persist installation host id once. No plaintext in
  config files.

### Protocol and DTOs

- Add daemon requests/DTOs for OAuth connection flow start/status/cancel (and completion where
  needed) carrying non-secret state; frontend never receives tokens. Authorize under the existing
  provider connection authority. Errors use typed auth-required/flow-expired states.

### Runtime and concurrency

- Own pending flow state in the daemon with task/timeout cleanup; loopback listener binds localhost
  ephemeral port; handle cancellation/deletion races. Token refresh uses `TokenManager` semantics
  (single-flight/coalesced refresh; retain rotated refresh token). 401 refresh-and-retry is bounded.

### Provider adapters

- x.ai: OpenAI Chat Completions against `https://api.x.ai/v1` using OAuth Bearer token.
- ChatGPT: dedicated Responses adapter that only sends allowed fields, always forces
  `stream:true` and `store:false`, builds input arrays, parses streamed responses and catalog
  slug/model metadata shape. Unit tests assert every forbidden field is stripped/refused.

### Frontend or operator surface

- `/connect` shows ChatGPT and x.ai OAuth entries, starts the flow, presents URL or device code
  with instructions, shows pending/complete/failed/cancel states, and lets user cancel. Existing
  connection list/delete includes them.

### Security and authorization

- Redaction tests across logs/DTOs/debug output; no secret printing to errors; flow state/PKCE
  validation through eggpass-auth; loopback-only binding; connection deletion revokes/clears
  stored credential and cancels pending flow.

### Documentation and static guards

- Update `architecture/provider.md`, `architecture/auth.md` (or provider-auth architecture doc),
  `docs/providers.md`, `docs/configuration.md` and `codegg.example.jsonc`; update provider
  catalog/qualification guards where the authoritative table changes.

## 7. Ordered work packages

### Work package A — Dependency, OAuth credential kind and storage

Intent: establish the embedded crate, credential representation and redaction boundaries.

Acceptance evidence: cargo build/tree resolution evidence, storage round-trip/redaction tests.

### Work package B — Daemon OAuth flows and /connect UI

Intent: run x.ai device and ChatGPT loopback flows end to end against a local stub OAuth server.

Acceptance evidence: integration tests for start/status/complete/cancel/expiry, loopback binding,
connection create/delete cleanup, TUI dialog states.

### Work package C — x.ai and ChatGPT adapters

Intent: make connected providers usable through the runtime.

Acceptance evidence: adapter request serialization tests for ChatGPT allowed/forbidden fields,
stream/store/input requirements, x.ai chat completions request, model listing parsing.

## 8. Failure, cancellation, restart, and contention semantics

Cancelling a flow stops listener/polling and discards transient state without creating a
connection; timeout expires the flow typed. Duplicate starts for the same connection/kind refuse or
replace cleanly without leaking listeners. Deleting a connection during a pending flow cancels it.
Missing/corrupt token material marks auth-required and does not crash; refresh failure preserves the
record for re-auth and surfaces a typed error. Concurrent refresh coalesces.

## 9. Compatibility and migration

Additive provider IDs/auth kind; existing connections and config keys unchanged. Device/browser
flows require user interaction and remain optional setup paths. No destructive migration; new
credential records are keyed additively and ignored by older code paths.

## 10. Required tests

### Focused unit tests

- OAuth credential serialization/redaction; host id persistence; adapter request shaping for both
  providers including every forbidden ChatGPT field.

### Integration tests

- Local stub OAuth server: ChatGPT authorization-code + callback exchange; x.ai device code/poll;
  refresh and 401 retry; cancel/expiry; connection deletion cleanup.
- `/connect` flow state rendering and actions.

### Restart and recovery tests

- Pending flow does not survive restart as an orphan listener; persisted credential reloads and
  refreshes; corrupt record reports re-auth.

### Contention and cancellation tests

- Concurrent flow start/cancel and refresh; deletion racing a callback.

### Security and negative tests

- Token never appears in DTO/log/error output; callback with bad state rejected; loopback listener
  rejects non-local bind assumptions; unauthenticated/unauthorized connection requests refused.

## 11. Required verification commands

```bash
cargo tree -p codegg -i eggpass-auth
cargo test -p codegg-providers --lib -- oauth
cargo test -p codegg --lib -- oauth
cargo test -p codegg-tui --lib -- connect
python3 scripts/check_provider_catalog_consistency.py
python3 scripts/check_provider_qualification.py
python3 scripts/check_provider_wire_boundary.py
python3 scripts/check_provider_connection_definition_authority.py
scripts/verify.sh quick
```

## 12. Documentation updates

- `docs/providers.md` — connecting ChatGPT/x.ai via OAuth and behavior/limits.
- `architecture/provider.md` and auth architecture doc — credential kind, flow ownership, adapter
  constraints, token refresh boundary.
- `docs/configuration.md` / `codegg.example.jsonc` if user config hints are needed.

## 13. Acceptance criteria

- `/connect` offers x.ai and ChatGPT OAuth entries; a flow can be started, cancelled and completed
  via the daemon with only non-secret state reaching the frontend.
- Tokens/refresh state persist and refresh through eggpass-auth; deletion clears/revokes credentials
  and cancels pending flows.
- x.ai uses Chat Completions and ChatGPT uses Responses-only forced streaming with the forbidden
  field set stripped/refused and input arrays enforced.
- No token/secret appears in tests' captured DTOs/logs.

## 14. Stop conditions

- If `eggpass-auth 0.1.2` cannot compile/resolve without changing workspace-wide HTTP dependency
  behavior, stop and report the dependency conflict.
- If upstream eggpass-auth lacks a required primitive and a local reimplementation would be needed,
  stop and report rather than rewriting OAuth.
- If live provider sign-in requires interactive consent outside what the user/environment supplies,
  report stub/wiring evidence and mark live sign-in unverified rather than substituting another auth
  mechanism.

## 15. Closure evidence required

Dependency resolution output, stub-flow integration tests, adapter serialization tests, redaction
evidence, guard results, docs updates, closure record; any real interactive sign-in evidence with
its exact scope and honesty about unverified live-account steps.

## 16. Handoff notes

Never read `~/.config/eggpass` credential files or reuse local eggpass account tokens; use only
the public crate and an isolated stub for tests. Do not print tokens or the OpenScale key. The
default shell cwd is another worktree; use absolute candidate paths.
