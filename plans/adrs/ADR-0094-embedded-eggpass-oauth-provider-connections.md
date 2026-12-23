# ADR-0094: Embedded Eggpass OAuth provider connections

Status: accepted — owner acceptance recorded 2026-12-15

Date: 2026-12-15
Accepted: 2026-12-15

Decision owners: repository owner (David Bowman)

Related specification sections:

- `plans/000-long-term-specification.md#11-daemon-owned-provider-connections-and-eggpool`
- `plans/000-long-term-specification.md#27-security-requirements`

Affected subsystem roadmaps:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md` — M004.

## Context

Providers with OAuth support for open-source agents (x.ai and ChatGPT) are requested for `/connect`.
CodeGG has no provider OAuth implementation: `src/auth/oauth.rs` scaffolding returns Unsupported and
`AuthConfig::OAuthDevice` is rejected. The owner's eggpass project already implements and proves
OAuth for x.ai (device flow, public client id, issuer `https://auth.x.ai`) and ChatGPT (browser
authorization-code flow, dynamic client id, resource `https://api.openai.com/v1`, host id
`urn:uuid:<uuidv4>`, forced streaming Responses requests). Its published crate `eggpass-auth
0.1.2` exposes `OAuthClient`, provider configs, authorization-code and device primitives, token
refresh/revocation, `TokenManager`, and a host-implemented `CredentialStore` trait; it does not
create a browser, listener, storage or UI. The owner selected embedding eggpass-auth OAuth over
using the running local eggpass proxy as an upstream provider or reimplementing OAuth.

## Decision drivers

- Avoid rewriting proven OAuth protocol handling while giving CodeGG native `/connect` entries.
- Keep browser/loopback listener, flow state, UI and credential persistence daemon-owned.
- Never expose tokens or client secrets in DTOs, logs, rendered surfaces or committed files.
- Support both x.ai Chat Completions and ChatGPT Responses-only streaming constraints faithfully.
- Resolve the `eggpass-auth` dependency's `eggfetch-core 0.4.1` against the workspace's 0.2.2.

## Considered options

### Option A — Embed eggpass-auth primitives in the daemon (chosen)

Add `eggpass-auth 0.1.2` as a dependency, expose OAuth connection start/complete/cancel as
daemon-owned flow state with loopback callback and device-code handling, and persist credentials
through the existing secret storage boundary. CodeGG owns the connection catalog entries, UI copy,
adapter construction and request shaping; eggpass-auth owns protocol steps.

### Option B — Run local Eggpass as an upstream provider only

Treat `http://127.0.0.1:8484/v1` as an OpenAI-compatible custom endpoint. Rejected: it does not
give native `/connect` OAuth, requires an external daemon/account state, and was not selected by
the owner.

### Option C — Implement OAuth directly in CodeGG

Rejected: duplicates proven device/authorization-code/token logic, including ChatGPT dynamic client
registration and host id handling, and increases security maintenance scope.

## Decision

CodeGG embeds `eggpass-auth 0.1.2` and adds two daemon-owned OAuth provider connection kinds to
the setup catalog: x.ai (device flow) and ChatGPT (browser authorization-code flow with loopback
callback). The daemon owns flow lifecycle (begin, status, complete, cancel, timeout), binds the
loopback listener to localhost on an ephemeral port, and stores resulting tokens/refresh state in
the existing secret store keyed to the connection. The frontend receives only flow state and the
authorization URL/code instructions — never tokens. The ChatGPT installation host id is generated
once and persisted; the dynamic client id returned on callback is stored and reused. x.ai uses an
OpenAI Chat Completions adapter at `https://api.x.ai/v1`. ChatGPT uses a Responses-only adapter at
`https://api.openai.com/v1` with `stream: true`, `store: false`, an input array, and the
eggpass-proven forbidden-field set stripped or refused before sending. Token refresh and 401
handling use `TokenManager`/refresh primitives and update persisted credentials atomically.
Deleting an OAuth connection removes its persisted credential record (revoking where supported)
and cancels any in-progress flow.

The workspace keeps its `eggfetch-core 0.2.2` declaration; if Cargo cannot resolve `eggpass-auth`'s
0.4.1 dependency alongside it, the implementation stops and isolates the dependency boundary rather
than changing global HTTP behavior silently.

## Consequences

### Positive

- Native `/connect` OAuth entries with one daemon-owned secret boundary.
- Proven OAuth protocol code reused; adapter constraints from eggpass retained.
- No runtime dependency on the local Eggpass daemon.

### Negative

- New external crate dependency and its transitive HTTP stack version.
- Interactive provider sign-in remains a user action; automated runs need a stub or user consent.
- ChatGPT Responses-only constraints require a dedicated adapter and tests.

### Neutral or deferred

- Other OAuth providers are out of scope.
- Live sign-in against real provider accounts is reported as verified only if a real interactive
  session completes; otherwise stub-flow and wiring evidence is reported.

## Compatibility and migration

Additive catalog entries and credential kind; existing API-key/bearer/local connections are
unchanged. No existing config key is reinterpreted. Persisted OAuth records are additive rows/keys
with the same redaction guarantees as other credentials; a connection with missing/corrupt token
material reports re-authentication required rather than crashing.

## Security and reliability implications

Loopback callback binds localhost only; state/PKCE validation is performed by eggpass-auth. Tokens,
client ids and refresh tokens never enter protocol DTOs, logs or rendered text. Flow cancellation,
timeout and connection deletion clean up pending listeners/tasks. Refresh failure surfaces a typed
auth-required failure; no secret is included. OAuth operations are authorized under the same
daemon connection authority as existing provider connection mutations.

## Verification

Stub OAuth server tests for x.ai device flow and ChatGPT authorization-code flow (start, callback,
exchange, refresh, cancel), credential persistence/redaction tests, adapter wire tests for ChatGPT
field stripping/stream/store and x.ai chat completions, setup catalog and provider guards, and
`scripts/verify.sh quick`. Any live interactive sign-in evidence is recorded separately with its
limits.

## Acceptance record

Accepted by the repository owner (David Bowman) on 2026-12-15 under work order 2, after the owner answered the design question by selecting embedded eggpass-auth OAuth over using the local eggpass proxy as an upstream or rewriting OAuth. Acceptance authorizes M004 only; it adds no OAuth provider beyond x.ai and ChatGPT and does not change existing API-key/bearer/local connection semantics.

## Supersession

None.

## Source verification

Verified 2026-12-15 against `eggpass-auth 0.1.2` published metadata/source, eggpass upstream routes
and provider constraints, and the candidate's `src/auth/oauth.rs`, `crates/codegg-providers/src/
setup_catalog.rs` and `src/core/eggpool.rs` boundaries.
