# Harness Usability and Provider Resilience Milestone 004 — Closure Status

Status: closed 2026-12-16

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/004-eggpass-oauth-providers.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Repository baseline reviewed: `work/workorder2-20261215` at `7d6ecfe39`.
Implementation commit: `81afbabe1` — embed eggpass OAuth provider connections (M004).
Upstream Eggpass branch: `feat/embed-provider-protocol` at `85b843c3bbe149e9f9c0c56c4f490fde08a5d648` (pushed to `origin`).

## 1. Executive finding

Milestone 004 is closed. `/connect` now offers ChatGPT (authorization code with a
loopback callback and PKCE) and x.ai (device code) OAuth connections through the embedded
`eggpass-auth` primitives and the shared upstream `eggpass-provider` crate. The daemon owns
flow state, the loopback listener, polling and the encrypted credential store; the frontend
receives only non-secret snapshots (flow id, state, authorization URL or verification URI and
code, instructions, expiry and error category).

ChatGPT connections use a Responses-only adapter at `https://api.openai.com/v1` that forces
`stream: true` and `store: false`, builds input arrays, and strips or refuses every forbidden
request field. x.ai connections use Chat Completions at `https://api.x.ai/v1` through the
same shared binding. Refresh is single-flight, retains a rotated refresh token, and a 401
triggers at most one refresh-and-retry. Deletion cancels pending flows and best-effort
revokes and clears the stored credential; duplicate flow starts cancel the prior flow; a
corrupt stored envelope reports typed re-authentication; expired OAuth records remain
refreshable rather than terminal `Expired`.

Live interactive provider consent for either provider was not exercised in this environment.
The stub authorization-code callback, device polling, persistence, refresh, cancellation and
deletion paths are tested, and the production `/connect` wiring runs those same flows; the
real provider sign-in remains unverified under the plan's §14 stop condition rather than
being claimed or replaced with another auth mechanism.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence |
|---|---|
| Embedded dependency with coexistence | Root `Cargo.toml` pins `eggpass-auth` and `eggpass-provider` at `85b843c3bbe149e9f9c0c56c4f490fde08a5d648`; both the root package and `codegg-providers` depend on them; `Cargo.lock` changes only `form_urlencoded 1.2.2` to `1.2.3`; upstream Eggpass tests 501 passed, `eggpass-provider` 70 passed and `eggpass-auth` 10 passed |
| OAuth credential kind, host id and encrypted persistence | `crates/codegg-providers/src/auth_types.rs`: `CredentialCapability::BearerOnly`, `Credential.oauth`, `put_oauth`, `load_oauth_credentials`, `oauth_credentials`, `oauth_host_id`, `encrypted_oauth` and `StoreFile.oauth_host_id`; tests `oauth_credentials_are_encrypted_redacted_and_round_trip`, `oauth_host_id_is_generated_once_and_persisted_across_reopen`, `oauth_store_rejects_wrong_issuer_and_reports_corruption_as_reauth` and `oauth_expired_record_is_refreshable_under_bearer_only` |
| Daemon-owned loopback PKCE and device flows | `src/auth/oauth.rs` `OAuthFlowService`: begin/status/cancel/cancel_pending_for_provider/revoke_credentials, loopback listener on `127.0.0.1:0` with the exact callback path and a 600 s timeout, device polling, duplicate-start cancellation, terminal retention, and `Drop` cancellation and task abort; root tests `chatgpt_loopback_flow_validates_callback_persists_credentials_and_reloads`, `xai_device_flow_completes_persists_credentials_and_redacts_secrets`, `duplicate_start_cancels_prior_flow_and_cancel_is_idempotent`, `cancel_during_blocked_token_exchange_leaves_no_connection`, `device_expiry_marks_flow_expired` and `dropping_service_releases_listener_and_clears_flows` |
| Protocol and authorization | `crates/codegg-protocol/src/core.rs` `ProviderOAuthBegin`/`Status`/`Cancel`; `provider.rs` `ProviderOAuthFlowDto`, `ProviderOAuthFlow`, `OAuthFlowStateDto` and `ProviderSetupEntryDto.auth_flow`; `authorization/policy.rs` descriptors `provider_oauth_begin`/`status`/`cancel` (`Opaque` with `ProjectConfigure` for begin/cancel, `Opaque` with `ProjectRead` for status); test `oauth_requests_are_authorized_as_opaque_configure_or_read` |
| x.ai and ChatGPT adapters | `crates/codegg-providers/src/oauth.rs` binds x.ai Chat Completions at `https://api.x.ai/v1` with `OAuthBinding`, shared token-manager refresh coalescing and one bounded 401 retry; `chatgpt.rs` forces `stream: true`/`store: false`, builds input arrays, strips or refuses the forbidden field set, and parses streamed SSE and slug/model metadata; tests `every_rejected_field_is_stripped_and_required_fields_enforced`, `request_builder_encodes_responses_input_and_forces_streaming`, `stream_posts_responses_with_bearer_and_translates_sse`, `models_normalizes_slug_catalogue_and_preserves_metadata`, `oauth_chat_completions_refreshes_once_and_retries_after_401`, `oauth_chat_completions_401_retry_is_bounded_to_one_refresh`, `oauth_chatgpt_responses_refreshes_once_and_retries_after_401` and `oauth_refresh_coalesces_concurrent_callers` |
| `/connect` frontend and cleanup | `setup_catalog.rs` OAuth entries `chatgpt_oauth`/`xai_oauth` and `SetupAuthFlow`; `connect.rs` OAuth waiting states, polling, Esc cancel, close cancellation and terminal states; `command_dispatch.rs` snapshot application, completion toast (`{provider} connected — OAuth sign-in complete`) and session selection refresh; TUI tests 72 passed under `--lib -- connect` and 26 under `--test tui_render -- connect`; deletion cancels pending flows and revokes credentials (`daemon_routes_oauth_flows_and_connection_delete_cancels_and_revokes`) |
| Security and redaction | Completed flow DTO debug and serialized output contain no access token, refresh token or authorization code; callbacks with a wrong state or wrong path return 400 and leave the flow pending; the loopback redirect origin is `http://127.0.0.1:<port>`; provider errors are redacted (`failed_token_exchange_redacts_provider_details`); corrupt stored envelopes report re-auth (`oauth_store_rejects_wrong_issuer_and_reports_corruption_as_reauth`); `oauth_binding_debug_never_renders_credentials`; flow requests serialize no secret (`oauth_requests_are_authorized_as_opaque_configure_or_read`) |
| Docs, skill and static guards | `architecture/auth.md`, `architecture/provider.md`, `architecture/audit.md`, `docs/providers.md`, `docs/configuration.md`, `codegg.example.jsonc` and `.opencode/skills/provider-auth/SKILL.md`; four provider guards, audit-coverage, master-key-resolver and TUI effect-registration guards pass |

## 3. Production implementation evidence

- `Cargo.toml`, `Cargo.lock`, `crates/codegg-providers/Cargo.toml`: pinned upstream OAuth crates and the single lockfile bump.
- `crates/codegg-providers/src/oauth.rs`, `chatgpt.rs`, `auth_types.rs`, `connection.rs`, `setup_catalog.rs`, `provider_core.rs`, `openai_compatible.rs`, `lib.rs`: OAuth kinds, credential capabilities, shared binding and token manager, store bridge, catalog entries, x.ai binding and ChatGPT Responses-only adapter.
- `crates/codegg-protocol/src/core.rs`, `provider.rs`: OAuth begin/status/cancel requests and non-secret flow DTOs.
- `crates/codegg-core/src/authorization/policy.rs`: `provider_oauth_begin`, `provider_oauth_status` and `provider_oauth_cancel` descriptors.
- `crates/codegg-core/src/audit_instrumentation.rs` and `architecture/audit.md`: the three OAuth operations classified as uninstrumented in-memory flow lifecycle/reads, with the authorization path auditing denials.
- `src/auth/oauth.rs`: full daemon `OAuthFlowService` with loopback listener, device polling, callback validation, timeouts, terminal retention, cancellation and revocation.
- `src/core/daemon.rs`, `daemon_construct.rs`, `daemon_family.rs`, `daemon_providers.rs`, `eggpool.rs`: daemon routing and handling, OAuth provisioning, secret context capture, and purge/deletion cleanup.
- `crates/codegg-tui/src/app/mod.rs`, `commands.rs`, `input.rs`, `types.rs`, `components/dialogs/connect.rs`, `runtime/command_dispatch.rs` and the `tui_render` connect fixtures: OAuth steps, snapshots, polling, Esc/close cancellation, completion toast and session-selection refresh.
- `scripts/check_master_key_resolver.py`: `load_oauth_credentials` recorded as an allowed read-only `get_master_key` caller so writes still use the creating resolver.

## 4. Verification executed

- `cargo tree -p codegg -i eggpass-auth --locked`: `codegg` and `codegg-providers` resolve `eggpass-auth` at revision `85b843c3`; upstream's `eggpass-provider` is pinned at the same revision.
- `cargo test -p codegg-providers --lib -- oauth`: 14 passed, 0 failed (367 filtered).
- `cargo test -p codegg --lib -- oauth`: 9 passed, 0 failed (5445 filtered).
- `cargo test -p codegg-tui --lib -- connect`: 72 passed, 0 failed (3804 filtered).
- `cargo test -p codegg-tui --test tui_render -- connect`: 26 passed, 0 failed (1271 filtered).
- `python3 scripts/check_provider_catalog_consistency.py`: passed.
- `python3 scripts/check_provider_qualification.py`: 4/4 checks passed.
- `python3 scripts/check_provider_wire_boundary.py`: passed.
- `python3 scripts/check_provider_connection_definition_authority.py`: all checks pass.
- `python3 scripts/check_audit_coverage.py --verbose`: 11/11 checks passed; `--self-test`: passed.
- `python3 scripts/check_master_key_resolver.py`: passed; `--self-test`: 8 cases passed.
- `python3 scripts/check_tui_effect_registration.py`: passed; `--self-test`: all checks passed.
- `python3 scripts/check_toast_disposition.py`: 557 sites across 55 files, 644 entries.
- `python3 scripts/check_test_portfolio.py`: 19404 functions, ceiling 19404.
- `scripts/verify.sh quick`: quick verification passed.
- `cargo build --locked -p codegg-cli --bin codegg`; `target/debug/codegg validate --config codegg.example.jsonc`: configuration valid.
- Upstream Eggpass at `85b843c3`: `cargo fmt --check`, `cargo clippy -D warnings`, full tests 501 passed, `eggpass-provider` 70 passed, `eggpass-auth` 10 passed and packaging checks passed.

## 5. Invariant review

Existing API-key, bearer, local and custom connections are unchanged. Tokens, refresh tokens,
client secrets and authorization codes never appear in DTOs, logs, errors, rendered surfaces or
committed files. OAuth flow state, the loopback listener and credential persistence stay
daemon-owned. Loopback binds only `127.0.0.1`; state and PKCE validation remain enforced;
flows are cancellable and cleaned up on close, drop and deletion. ChatGPT request shaping and
the x.ai endpoint stay within the published provider constraints.

## 6. Failure and recovery review

A cancel during a blocked token exchange leaves no connection; failed exchanges redact
provider details; device expiry marks the flow expired; a corrupt credential envelope reports
typed re-auth; deletion cancels pending flows and revokes or clears stored credentials;
duplicate flow starts cancel the previous flow; dropping the service releases the listener
and aborts flow tasks; terminal flows are retained only within the bounded retention window.
Refresh is coalesced and a 401 triggers at most one refresh-and-retry.

## 7. Migration and compatibility review

The OAuth credential fields (`encrypted_oauth`, `oauth_host_id`) and flow DTO fields are
additive with serde defaults, so existing credential records, connection rows and model
strings remain valid with no data migration. `Cargo.lock` changes only `form_urlencoded`
`1.2.2` to `1.2.3`; no workspace-wide HTTP behavior was changed, and Cargo keeps the
upstream `eggfetch-core 0.4.1` dependency separate from the workspace's `0.2.2` pin.

## 8. Security review

OAuth credentials persist only in the existing encrypted credential store, with an additive
`encrypted_oauth` envelope and a stable per-installation host id. Flow snapshots, serialized
DTOs and debug output carry no secret. The loopback listener binds `127.0.0.1:0` and serves
only the exact callback path; wrong state or path answers 400 and leaves the flow pending.
Provider errors are redacted. Deletion cancels pending flows and best-effort revokes the
credential. The three flow operations are authorized as opaque project configure/read.
Tests read only a stub server and never touch `~/.config/eggpass`.

## 9. Documentation and operations

Updated `architecture/auth.md` and `architecture/provider.md` with the OAuth capability, flow,
storage, adapter and testing contracts; `architecture/audit.md` with the operation
classification; `docs/providers.md` with the OAuth provider entries and behavior;
`docs/configuration.md` and `codegg.example.jsonc` with the `/connect`-only configuration
path; and `.opencode/skills/provider-auth/SKILL.md` with the provider-auth ownership map.
Each updated document carries a dated 2026-12-16 source-verification note that explicitly
records live interactive sign-in as unverified.

## 10. Unresolved findings

Live interactive provider sign-in for ChatGPT and x.ai was not performed: neither flow was
completed against a real provider account in this environment. Stub callback/device flows,
credential persistence and refresh, cancellation, deletion cleanup and production `/connect`
wiring are tested; real account consent remains unverified under plan §14.

## 11. Roadmap disposition

Milestone 004 is complete. Milestones 005–009 remain ready for handoff and are unaffected;
no registered plan lists 004 as a blocker (plan 009 still depends on 003, 005, 006, 007 and
008).

## 12. Registry updates

- Registry subsystem row updated to M001–M004 closed, M005–M009 ready.
- Implementation-plan table row M004 marked closed with this closure record.
- Roadmap status table row 004 marked closed with this closure record.
- No corrective plans were opened by this milestone.
