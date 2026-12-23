# Harness Usability and Provider Resilience Milestone 010 — Closure Status

Status: closed 2026-12-16

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/010-durable-provider-registration-and-openscale-reasoning-wire.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Repository baseline reviewed: `work/workorder2-20261215` at `a9818a64d` plus the uncommitted Milestone 005 changes.
Implementation commit: `9d945e8b4` — feat(providers): durable connection registration, OpenScale reasoning wire, slow-provider bounds (M005 + M010).

## 1. Executive finding

Milestone 010 is closed. Durable-only setup-catalog connections now register for turns and
process-wide listings through the existing credential authority, a reviewed OpenScale request carries
`reasoning_effort: "max"` to the wire, daemon admission accepts the declared OpenScale ladder for
`deepseek/deepseek-v4.1-flash`, and named or `other:`-prefixed provider segments resolve the shipped
OpenScale adapter. The live isolated OpenScale proof required by Milestone 005 and Milestone 009 is
complete: one `deepseek/deepseek-v4.1-flash` request at `max` reasoning finished with ledger
`outcome=ok` and a measured TTFS of 53.9 s wall (52.4 s provider elapsed from stream setup) under
default provider bounds, with zero timeout events and no plaintext key in receipts or isolated state.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Durable-only connection registers for a turn and process-wide | `crates/codegg-providers/src/provider_core.rs` `register_durable_connection_pins`, `TurnConnectionRoute`, `credential_is_optional`; tests `register_connections_builds_openscale_from_the_connection_route`, `turn_registers_openscale_from_the_pinned_connection_route`, `register_connections_builds_credentialless_custom_connection_from_route`, `turn_registers_credentialless_custom_connection_from_route`, `register_connections_refuses_custom_route_without_endpoint`, `register_connections_skips_durable_route_for_disabled_provider`, `durable_pin_with_empty_secret_is_refused_for_required_provider` | pass | Isolated `codegg providers` prints `openscale - openscale-live` where it previously printed "No providers configured" |
| Optional-credential route uses its stored endpoint with no Authorization header | Loopback capture-server test `register_connections_builds_credentialless_custom_connection_from_route`; empty-secret synthesis only for a catalog definition declaring credentials optional | pass | Required-missing still returns `connection_credential_missing`; required-empty fails typed |
| OpenScale keeps `reasoning_effort` on the wire | `crates/codegg-providers/src/openai_compatible.rs` `OPENAI_COMPATIBLE_REASONING_EFFORT_PASSTHROUGH_PROVIDERS` and `forwards_reasoning_effort`; `try_build_body`; tests `reviewed_passthrough_providers_forward_reasoning_effort_verbatim`, `strips_reasoning_effort_flag_matches_the_declared_provider_list`, `wire.rs` body contract test | pass | Other generic compatible providers still omit `reasoning_effort` and all keep the other four generation controls omitted |
| OpenScale capability adapter and provider-segment normalisation | `crates/codegg-core/assets/model-adapters/openscale.toml`; `provider_for` in `crates/codegg-core/src/model_profile/adapter.rs`; tests `provider_for_normalises_named_and_storage_prefixed_segments`, `openscale_deepseek_declares_reasoning_capability_for_qualified_addresses` in `codegg-core`; `an_openscale_model_publishes_its_published_ladder` in `session_selection`; `openscale_max_reasoning_is_admitted_without_a_notice` in `daemon_turns`; `an_openscale_ladder_offers_its_efforts_and_disable` in `codegg-protocol`; `an_openscale_model_cycles_its_published_ladder_including_disable` in `codegg-tui` | pass | Adapter matches `deepseek/deepseek-v4.1-flash` and `deepseek-v4.1-flash`; labels `low`/`high`/`max`, disable supported, budget unknown; context 1,048,568, max output 384,000 |
| Live OpenScale max-reasoning call completes without timeout | Receipt `/Users/davidbowman/projects/screenshots/workorder2/receipts/005-slow-provider/` (`verdict.txt`, `timing.txt`, `provider-turn-log.txt`, `db/turn-request-ledger.txt`, `key-leak-audit.txt`, `screens/`, `text/`, `driver/run-005-slow-provider.sh`) | pass | Ledger: model `deepseek/deepseek-v4.1-flash`, effort `max`, outcome `ok`, one row, `attempt_index=0`; TTFS 53,927 ms wall / 52,409 ms provider elapsed; zero timeout log lines; `LEAK_FILES=none` |
| Documentation and guards reflect the contract | `architecture/provider.md`, `architecture/model-adapters.md`, `docs/providers.md` (dated 2026-12-16 Source verification); model-profile, provenance, connection-authority, wire-boundary, qualification and resilience guards | pass | Guard list and results in §4 |

## 3. Production implementation evidence

- `crates/codegg-providers/src/provider_core.rs`: `TurnConnectionRoute` on `TurnCredentialPin` and
  `TurnCredentialLocator`; `credential_is_optional`; `register_durable_connection_pins` runs after
  the builtin/OAuth branches in `register_builtins_with_store`, skips already registered keys and
  disabled ids, refuses required/unknown empty secrets under the registration key, and builds through
  `build_durable_provider`; `register_builtin_with_config_connections` and
  `register_builtin_with_config_for_turn` accept a missing stored record only for optional routes and
  pin the route; `openscale` removed from `OPENAI_COMPATIBLE_STRIPPING_PROVIDERS`.
- `crates/codegg-providers/src/lib.rs`: re-exports `TurnConnectionRoute`.
- `crates/codegg-providers/src/openai_compatible.rs`: `OPENAI_COMPATIBLE_REASONING_EFFORT_PASSTHROUGH_PROVIDERS`,
  `forwards_reasoning_effort` and the `try_build_body` omission branch.
- `crates/codegg-providers/src/wire.rs`: wire body test for `openscale` keeping `reasoning_effort`.
- `crates/codegg-core/src/model_profile/adapter.rs`: `provider_for` normalises `KIND:NAME` and an
  `other:` prefix through `provider_segment` and `kind_of_segment`.
- `crates/codegg-core/assets/model-adapters/openscale.toml`: shipped per-model adapter record.
- `src/core/session_selection.rs`: `connection_route` and `connection_credential_locator`; both
  locator construction sites attach the route.
- `src/core/daemon_turns.rs`: both pinned locator construction sites use
  `connection_credential_locator`; test locator literals carry `connection: None`.
- `crates/codegg-protocol/src/core.rs`: repaired the pre-existing `ProviderSetupEntryDto` test literal
  that lacked `auth_flow`, which had prevented the protocol test suite from compiling.
- `crates/codegg-protocol/src/provider.rs`, `crates/codegg-tui/src/app/mod.rs`,
  `crates/codegg-tui/src/commands/reasoning.rs`: capability-option, stripping-loop and reasoning-cycle
  tests for the OpenScale ladder.

## 4. Verification executed

### Commands run

```bash
CARGO_BUILD_JOBS=2 cargo test -p codegg-providers --lib --locked -- provider_core
CARGO_BUILD_JOBS=2 cargo test -p codegg-providers --lib --locked -- openai_compatible
CARGO_BUILD_JOBS=2 cargo test -p codegg-core --lib --locked -- model_profile
CARGO_BUILD_JOBS=2 cargo test -p codegg-protocol --lib --locked
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- daemon_turns
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- session_selection
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked -- reasoning
python3 scripts/check_model_profile_capability_mirror.py
python3 scripts/check_reasoning_offer_provenance.py
python3 scripts/check_provider_resilience_ownership.py
python3 scripts/check_provider_wire_boundary.py
python3 scripts/check_provider_connection_definition_authority.py
python3 scripts/check_provider_qualification.py
python3 scripts/check_reasoning_intent_fidelity.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
scripts/verify.sh quick
CARGO_BUILD_JOBS=2 cargo build -p codegg-cli --bin codegg --locked
env -i HOME=$REPO/target/w2p003/p003_home PATH=/usr/bin:/bin CODEGG_DAEMON_HOME=$REPO/target/w2p003/p003_daemon target/debug/codegg providers
/Users/davidbowman/projects/screenshots/workorder2/receipts/005-slow-provider/driver/run-005-slow-provider.sh
```

### Results

- `provider_core`: 61 passed; `openai_compatible`: 17 passed; `codegg-core model_profile`: 44 passed;
  `codegg-protocol` lib: 369 passed; `daemon_turns`: 36 passed; `session_selection`: 11 passed;
  `codegg-tui reasoning`: 29 passed. All failed 0.
- All nine guards passed; `scripts/verify.sh quick` passed (`target/w2p010-quick.log`).
- `python3 scripts/check_comment_budget.py --bank` and
  `python3 scripts/check_test_portfolio.py --bank --reason "plan 010 durable provider registration, OpenScale reasoning wire, and capability regression tests"`
  re-banked the permits after the added comments and tests; the ceiling is 19,442 dated 2026-12-16 at
  `a9818a64d385`.
- Isolated read-only `codegg providers` output: `openscale - openscale-live`.
- Live receipt (clean run): `verdict.txt` records `model_requested=deepseek/deepseek-v4.1-flash`,
  `model_ledger=deepseek/deepseek-v4.1-flash`, `reasoning_effort_ledger=max`, `ledger_outcome=ok`,
  `ledger_rows=1`, `final_text_observed=1`, `timeout_log_lines=0`, `key_leak_audit=LEAK_FILES=none`,
  `provider_timeout_config=defaults (300000/300000/180000, attempts=3)`.
- `timing.txt`: submitted 2026-12-16T08:53:39Z; provider stream setup started +1,518 ms; setup
  completed +11,714 ms (`setup_elapsed_ms=10195`); first event `text_delta` at
  2026-12-16T08:54:33.288Z with `elapsed_ms=52409` and wall TTFS 53,927 ms; `finish` event and
  `provider attempt succeeded` logged for `provider=openscale-live model=deepseek/deepseek-v4.1-flash`;
  reply text `17:22` observed 54,122 ms after submit. `provider-turn-log.txt` holds one attempt id and
  zero timeout/failure lines.
- `db/turn-request-ledger.txt`: one row
  `9066797a-6b88-4cad-8f7f-95f6ef43071b|1|0|deepseek/deepseek-v4.1-flash|max|ok|1797411220877`.
- `key-leak-audit.txt`: `LEAK_FILES=none` over receipt captures, daemon log, config, provenance and
  both isolated state roots (`target/w2p005-live/home`, `target/w2p005-live/daemon`).
- One earlier live attempt was discarded as measurement-invalid because the expected reply token appeared
  in the submitted prompt and matched the prompt echo; the receipt is the clean rerun above. The
  discarded run's own ledger also recorded `effort=max` and `outcome=ok`.

## 5. Invariant review

- **One credential authority per turn.** Pins carry the connection route and the stored credential;
  there is no config, environment or store fallback for a pinned provider. A missing record is accepted
  only when the setup definition declares credentials optional, and the synthesised empty credential sends
  no Authorization header (capture-server test). Required-missing, required-empty and disabled routes keep
  their typed refusals.
- **One construction path.** Every durable pin builds through `build_durable_provider`; no second
  builder was added.
- **Generic compatible omission stays.** Only the reviewed `openscale` id forwards
  `reasoning_effort`; every other compatible id still omits it and the four other generation controls,
  and `ProviderCapabilities::strips_reasoning_effort` remains truthful to the wire.
- **Open labels.** `reasoning_capability` declares `low`/`high`/`max` and disable; no label is
  normalised or widened, and an undeclared label still produces the daemon drop notice.

## 6. Failure and recovery review

- A durable build failure is recorded under the registration key and surfaces as the turn-scoped
  unresolved/credential error rather than silently substituting another provider.
- Disabled providers are skipped; an already registered key is never overwritten.
- Cancellation and retry behavior are unchanged from Milestone 005; the live run used one attempt and
  the retry loop was not entered.
- A custom route without an endpoint is refused as `Invalid` naming `base_url`.
- The live call shows a 10.2 s setup phase and a 52.4 s first-event wait completed under the default
  300 s setup/first-event bounds without an idle-timeout warn event.

## 7. Migration and compatibility review

No storage or wire schema migration. `TurnCredentialLocator.connection` is an optional field and
existing literals were updated explicitly. Builtin and OAuth registration order and behavior are
unchanged; durable pins register only when the registration key is still absent. The new adapter asset
narrows no existing adapter, and generic compatible stripping is unchanged.

## 8. Security review

The OpenScale key was extracted from the work-order file at runtime into the driver shell variable only,
entered through the masked TUI field with command output suppressed, and stored only in the isolated
encrypted credential store. The key prefix does not occur in receipt screenshots, text captures, database
dumps, logs, config, timing/verdict files, provenance, or isolated HOME/daemon trees
(`LEAK_FILES=none`). The driver never echoes the key. Only the work-order key and
`deepseek/deepseek-v4.1-flash` were used for the live test.

## 9. Documentation and operations

- `architecture/provider.md`: Turn Credential Authority locator/route, Registration Flow durable pin
  paragraph, `ProviderCapabilities::for_provider` stripping/passthrough lists, config-only provider
  registration and the OpenScale reasoning wire exception; dated 2026-12-16 Source verification.
- `architecture/model-adapters.md`: adapter count and `openscale.toml` row, provider-segment
  normalisation in resolution, OpenScale per-model record section; dated 2026-12-16 Source verification.
- `docs/providers.md`: user-facing OpenScale reasoning ladder and verbatim forwarding note.
- Guards listed in §4 remain green; comment budget and test portfolio re-banked.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | The TUI status line showed reasoning `default` during/after the live call while the ledger request effort was `max` (`text/final.txt` right column reads `deepseek/deepseek-v4… default`). | Display-only; the request reached the provider with `max` and the provider answered `ok`. | Milestone 008's truthful runtime model/reasoning display owns this; recorded in the Milestone 005/010 receipts, not blocking. |
| low | The live proof exercised one request under default bounds with a 53.9 s TTFS; a concurrent two-call queue wait approaching the 300 s first-event bound was not reproduced. | The default bounds are proven for the observed call and unit-tested for long waits, but the worst-case queue wait remains unmeasured live. | Milestone 009 live acceptance exercises sustained OpenScale runs and records TTFS/queue behavior. |

## 11. Roadmap disposition

Milestone 010 is complete and closed. Milestone 005 is closed by its own closure record
(`plans/closure/harness-usability-and-provider-resilience/005-status.md`), which references this
corrective pass for its live proof. Milestones 006, 007 and 008 remain ready; Milestone 009 still
depends on 006, 007 and 008 in addition to the now-closed 003 and 005.

## 12. Registry updates

- Registry subsystem row updated to M001–M005 closed, M006–M009 ready, with closures for M004, M005 and
  M010 recorded.
- Implementation-plan table rows M005 and M010 marked closed with their closure records.
- Roadmap milestone status table rows 005 and 010 marked closed with this plan's closure record.
- Milestone 003's closure record stays historical; its durable-only registration gap is corrected by
  this milestone.

## Source verification

Verified 2026-12-16 against the tree at `9d945e8b4` (Milestone 005 + Milestone 010 implementation),
the focused test/guard runs listed in §4, the isolated `codegg providers` output, and the live receipt
under `/Users/davidbowman/projects/screenshots/workorder2/receipts/005-slow-provider/`.
