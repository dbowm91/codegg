# Harness Usability and Provider Resilience Milestone 003 — Closure Status

Status: closed 2026-12-15

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/003-provider-catalog-and-local-connections.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Repository baseline reviewed: `work/workorder2-20261215` at `7d6ecfe39`.
Implementation commit: `2662e36a7` — add catalog providers and local connections (M003).

## 1. Executive finding

Milestone 003 is closed. `/connect` now offers OrcaRouter, OpenScale, Fireworks,
Neuralwatt, Ollama, LM Studio and the first-class custom OpenAI-compatible endpoint through
the setup catalog. Hosted entries pin reviewed endpoints and require a credential; Ollama and
LM Studio use loopback defaults (`http://127.0.0.1:11434/v1` and
`http://127.0.0.1:1234/v1`) and admit an absent credential; `custom` requires an http(s)
endpoint and accepts optional credentials. Credentialless connections provision, refresh and
rotate without storing a secret, send no `Authorization` header, and record the honest
`no_credential_required` health verdict. Multiple connections of one provider with distinct
names stay independently active and removable, and blocked deletion names its blocking
references.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence |
|---|---|
| Catalog entries and endpoints | `setup_catalog.rs` definitions plus `catalog_capability_matrix_is_pinned` and `every_fixed_definition_has_a_non_empty_http_prefix` |
| Provider construction for each new ID | `every_connectable_definition_builds_through_the_durable_builder`; `generic_custom_compatible_provision_succeeds` |
| Local/no-auth and custom endpoint behavior | `a_connect_derives_its_endpoint_from_the_provider_catalog`; `generic_unsupported_provider_and_credential_kind_are_typed`; `generic_custom_compatible_provision_succeeds` |
| Secret-free catalog DTOs | `ProviderSetupEntryDto` carries only a `credential_required` boolean; credential stays `Option<SecretInput>` with redacted `Debug`; TUI restoration test asserts catalog and create requests leak no secret |
| TUI `/connect` rendering/selection | `crates/codegg-tui/src/components/dialogs/connect.rs` tests and `connect_tui_restoration_keyboard_mouse_cancel_and_secrecy` (including blank optional Ollama flow) |
| Multiple same-provider add/remove | `a_second_name_adds_a_connection_beside_the_first`; `a_removal_drops_the_credential_with_the_row` (blocked reference then purge) |
| Live OpenScale connection probe | `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/connection-probe/` — connection active, 19 models discovered including `deepseek/deepseek-v4.1-flash`, `LEAK_FILES=none` |
| Docs and example config | `docs/providers.md`, `docs/configuration.md`, `architecture/provider.md`, `codegg.example.jsonc` (validated 2026-12-15) |

## 3. Production implementation evidence

- `crates/codegg-providers/src/setup_catalog.rs`: new base-URL constants and definitions;
  `ProviderDefinition.credential_required` (default `true`, optional for `ollama`,
  `lm_studio`, `custom`); `build_durable_provider` falls back to the catalog default
  endpoint for compatible providers.
- `crates/codegg-protocol/src/provider.rs`: `CreateProviderConnectionRequest.credential`
  is optional and `ProviderSetupEntryDto.credential_required` is additive with a default.
- `src/core/eggpool.rs`: `EggpoolError::CredentialRequired`; optional
  `normalize_generic` credential handling; `declaration_input/declaration_for_spec` write
  `ConfigAuthConfig::None` for credentialless declarations; `create_connection`,
  `create_inner`, `refresh_inner` and `rotate_transaction` accept no stored credential;
  health records `no_credential_required`; failed credentialless provisioning removes the
  declaration and marks the row `Error`.
- `crates/codegg-providers/src/connection.rs` and
  `crates/codegg-providers/src/openai_compatible.rs`: optional-credential fallback and no
  `Authorization` header when the secret is empty.
- `crates/codegg-tui/src/components/dialogs/connect.rs` and `crates/codegg-tui/src/app/mod.rs`:
  optional blank credential step, truthful `(optional)` labels and review state; rotation
  remains credential-required.
- `src/core/daemon.rs`, `src/core/daemon_providers.rs`: typed `credential_required` error
  mapping and catalog DTO flag.

## 4. Verification executed

- `cargo test -p codegg-providers --lib --locked -- setup_catalog`: 16 passed, 0 failed.
- `cargo test -p codegg --lib --locked -- eggpool`: 70 passed, 0 failed.
- `cargo test -p codegg-tui --lib --locked -- connect`: 64 passed, 0 failed.
- `cargo test -p codegg-tui --test tui_render --locked -- connect`: 26 passed, 0 failed.
- `python3 scripts/check_provider_catalog_consistency.py`: passed.
- `python3 scripts/check_provider_qualification.py`: 4/4 checks passed.
- `python3 scripts/check_provider_wire_boundary.py`: passed.
- `python3 scripts/check_provider_connection_definition_authority.py`: all checks pass.
- `bash scripts/check_provider_connections_m4_coverage.sh`: passed.
- `bash scripts/check_provider_connections_tombstone_compat.sh`: passed.
- `python3 scripts/check_test_portfolio.py`: 19372/19372 passed.
- `python3 scripts/check_test_assertion_quality.py`: passed.
- `python3 scripts/check_test_duplication.py`: passed.
- `python3 scripts/check_comment_budget.py`: passed after deliberate
  `python3 scripts/check_comment_budget.py --bank` (143465 lines, 1282885 words).
- `target/debug/codegg validate --config codegg.example.jsonc`: configuration valid.
- `scripts/verify.sh quick`: 148 guards passed, 0 failed; type-check passed.
- Live probe driver: `receipts/009-live-acceptance/connection-probe/driver/run-003-connection-probe.sh`
  exited 0 under isolated `HOME`, `CODEGG_DAEMON_HOME` and workspace.

## 5. Invariant review

Existing catalog entries, credential requirements, connection naming, rotation, and
blocked-deletion/tombstone semantics are unchanged. Credentials remain daemon-owned, absent
from DTOs and logs, and existing config declarations continue to default to `stored` auth.
Provider qualification/wire guards stay green.

## 6. Failure and recovery review

A malformed custom endpoint is refused typed (`InvalidEndpoint`), a missing required
credential returns `credential_required`, and a credentialless provisioning failure removes
the global declaration and records row state `Error` rather than `CredentialMissing`.
Optional connections remain refreshable and endpoint-only rotation keeps working after restart
from config/store.

## 7. Migration and compatibility review

Catalog IDs and the optional credential request field are additive. Existing connection rows,
declarations, and model strings remain valid with no migration; serde defaults preserve old
DTO round-trips.

## 8. Security review

The OpenScale key was read from the work-order file at runtime, entered into the masked TUI
field with suppressed command output, persisted only in the isolated encrypted credential
store, and never written to tracked files or receipts. `key-leak-audit.txt` records no
plaintext prefix in screenshots, text captures, database dumps, driver logs, or isolated state.

## 9. Documentation and operations

Updated `docs/providers.md` (catalog entries, loopback defaults, optional credential,
multiple connection removal), `docs/configuration.md` (`auth: none` credentialless
declarations and explicit endpoint requirement), `architecture/provider.md` (definition
authority and credentialless transport/health contract), and `codegg.example.jsonc` with
isolated local Ollama/custom examples. Each updated document carries a dated
`## Source verification` entry.

## 10. Unresolved findings

None. Live model download/inference latency and OpenAI-compatible remote behavior remain
subject to Milestones 005 and 009 acceptance.

## 11. Roadmap disposition

Milestone 003 is complete. Its hard dependency for Milestone 004 (catalog shape) is now
satisfied; 004 remains ready for handoff. Milestones 005–009 are unaffected.

## 12. Registry updates

- Registry subsystem row updated to M001–M003 closed, M004–M009 ready.
- Implementation-plan table row M003 marked closed with this closure record.
- Roadmap status table row 003 marked closed with this closure record; row 004 blocker
  removed because 003 is closed and ADR-0094 is accepted.
- No corrective plans were opened by this milestone.
