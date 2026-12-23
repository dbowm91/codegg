# Harness Usability and Provider Resilience Milestone 003 — Provider catalog and local connections

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/003-status.md`

Repository baseline: `work/workorder2-20261215` at `7d6ecfe39`

Source roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#11-daemon-owned-provider-connections-and-eggpool`

Applicable ADRs:

- `plans/adrs/ADR-0094-embedded-eggpass-oauth-provider-connections.md` (catalog shape for OAuth entries)

Primary class: capability

## 1. Objective

Extend `/connect` with orcarouter, openscale, fireworks, neuralwatt, ollama, LM Studio and a
first-class custom endpoint, ensuring local endpoints need no mandatory credential and multiple
connections of the same provider can be added and removed.

## 2. Why this milestone is ready

The setup catalog, daemon provider setup listing and connection create/delete flows already exist;
multiple same-kind connections are supported by unique display names in the eggpool store. This
milestone is additive catalog/config/frontend work and can land before OAuth entries.

## 3. Current implementation evidence

- `crates/codegg-providers/src/setup_catalog.rs` defines 20 provider entries including
  `custom` ("Custom OpenAI-compatible", api_key/bearer, endpoint required). No orcarouter,
  openscale, fireworks, neuralwatt, ollama or lm studio entries exist.
- `src/core/daemon_providers.rs` publishes `provider_setup_catalog()` and handles
  `ProviderConnectionCreate`; `crates/codegg-providers/src/setup_catalog.rs`
  `build_durable_provider` constructs durable providers. `src/core/eggpool.rs` supports distinct
  display names for same-kind connections and refuses same-name different-endpoint conflicts;
  `ConnectionDelete` removes declarations/rows/credentials when references allow.
- TUI: `crates/codegg-tui/src/components/dialogs/connect.rs` and
  `commands/provider_connections.rs` drive `/connect` and `/connections`.
- Config schema has a global `connections` map and qualified model syntax
  `KIND:NAME/MODEL` documented in `docs/providers.md`/`docs/configuration.md`.
- Guards: `check_provider_catalog_consistency.py`, `check_provider_qualification.py`,
  `check_provider_wire_boundary.py`, `check_provider_connection_definition_authority.py`,
  `check_provider_connections_m4_coverage.sh`, `check_provider_connections_tombstone_compat.sh`.
- Verified base URLs: OrcaRouter `https://api.orcarouter.ai/v1`, OpenScale
  `https://api.openscale.so/v1`, Fireworks `https://api.fireworks.ai/inference/v1`,
  Neuralwatt `https://api.neuralwatt.com/v1`; standard local defaults Ollama
  `http://127.0.0.1:11434/v1` and LM Studio `http://127.0.0.1:1234/v1`.

## 4. Invariants that must not regress

- Existing provider entries and connection behavior remain compatible; no credential is required
  where the provider does not require one.
- Credentials remain daemon-owned and never appear in DTOs/logs.
- Connection names are unique per kind; duplicate same-kind connections with distinct names remain
  addable and independently removable.
- Model qualification/wire guards stay green and catalog descriptors remain the single authority.

## 5. Scope

### In scope

- Catalog entries for orcarouter, openscale, fireworks, neuralwatt, ollama, lm studio.
- First-class custom endpoint entry in `/connect` (endpoint required, credentials optional).
- Optional/no-auth field handling and endpoint defaults for local providers; model discovery/manual
  model addition path works for them.
- Verification/tests for multiple same-provider add and remove.

### Explicitly out of scope

- OAuth connections (Milestone 004).
- Auto-starting local inference servers or probing/pulling models.
- Provider fallback/routing.

## 6. Required production changes

### Core/domain and provider catalog

- Add setup descriptors with stable IDs (choose lower-case IDs such as `orcarouter`,
  `openscale`, `fireworks`, `neuralwatt`, `ollama`, `lm_studio` or the catalog's existing
  convention), display names, wire family/profile, defaults, credential requirements and endpoint
  editability. Local entries use loopback defaults and optional/no credential; custom keeps
  endpoint-required behavior with label/copy reflecting arbitrary OpenAI-compatible endpoints.
- Ensure provider construction accepts the new descriptors and model-list fetch/refresh works where
  the endpoint supports OpenAI-compatible `/models`.

### Protocol and DTOs

- Setup catalog entries carry whatever existing fields `/connect` needs; add only additive fields
  if local no-auth descriptors require them. No secret fields in DTOs.

### Frontend or operator surface

- Render the new providers and local/custom choices clearly in `/connect`; allow multi-connection
  creation under distinct names and removal via `/connections`, surfacing blocked-reference
  messages truthfully.

### Documentation and static guards

- Update `docs/providers.md`, `docs/configuration.md`, `architecture/provider.md`,
  `codegg.example.jsonc`; keep catalog consistency/qualification guards passing (update expected
  tables only where the guard defines an authoritative source).

## 7. Ordered work packages

### Work package A — Catalog descriptors and construction

Intent: make new providers constructible and discoverable.

Required changes: descriptor entries, validation, model-list behavior, unit tests.

Acceptance evidence: catalog listing tests and construction tests for each new ID.

### Work package B — /connect local/custom and multi-connection lifecycle

Intent: user can add/remove multiple connections including local and custom.

Required changes: dialog rendering/selection for no-auth local entries and custom endpoint;
connection create/delete tests; docs.

Acceptance evidence: TUI dialog tests and daemon connection tests adding two same-kind connections
and deleting one without disturbing the other.

## 8. Failure, cancellation, restart, and contention semantics

Unknown/unreachable endpoints surface typed connection/model-refresh errors without crashing or
leaking credentials. Duplicate names are refused with a clear message; same provider with a second
name succeeds. Deletion blocked by model references reports the blocking references and tombstones
as existing code does. Restart reloads connections from config/store unchanged.

## 9. Compatibility and migration

Additive catalog IDs; existing config connections and model IDs remain valid. New descriptors
default to config declarations compatible with existing schema; no migration unless additive
optional fields are introduced. Removed/retired provider behavior unchanged.

## 10. Required tests

### Focused unit tests

- Setup catalog contains new entries with expected endpoints/auth/credential rules.
- Provider builder constructs each new provider, including local no-auth and custom endpoint.

### Integration tests

- Daemon create/list/delete connection tests for two same-kind connections with distinct names.
- TUI `/connect` rendering/selection tests for all new/provider local/custom entries.

### Security and negative tests

- Local descriptors require no API key; custom endpoint without endpoint is refused; malformed
  endpoint refused; secrets absent from catalog DTO/logs.
- Deleting a referenced connection reports the blocker.

## 11. Required verification commands

```bash
cargo test -p codegg-providers --lib -- setup_catalog
cargo test -p codegg --lib -- eggpool
cargo test -p codegg-tui --lib -- connect
python3 scripts/check_provider_catalog_consistency.py
python3 scripts/check_provider_qualification.py
python3 scripts/check_provider_wire_boundary.py
scripts/verify.sh quick
```

## 12. Documentation updates

- `docs/providers.md` (supported providers, local endpoints, multiple connections, custom endpoint)
- `docs/configuration.md` and `codegg.example.jsonc`
- `architecture/provider.md`

## 13. Acceptance criteria

- `/connect` offers orcarouter, openscale, fireworks, neuralwatt, ollama, LM Studio and a custom
  endpoint option first class.
- Ollama/LM Studio connect to their loopback defaults without requiring an API key; custom requires
  an endpoint and accepts optional credentials.
- Two connections of the same provider with different names can be added and independently removed.

## 14. Stop conditions

- If a provider guard requires an authority/qualification table update that changes wire behavior
  outside catalog descriptors, stop and document the wider change.
- If local no-auth cannot be represented without a protocol-breaking DTO change, stop and report.

## 15. Closure evidence required

Catalog/provider/daemon/TUI test output, guard results, docs update, and an OpenScale connection
probe (key supplied at runtime, never committed) recorded in plan 009 receipts.

## 16. Handoff notes

Name collisions with existing IDs must be checked across crates and config docs. Never commit or
log the OpenScale key. The default shell cwd is a different worktree; use absolute candidate paths.
