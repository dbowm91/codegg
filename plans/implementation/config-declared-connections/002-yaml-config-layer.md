# Config-Declared Connections Milestone C002 — A YAML configuration layer carries a connection declaration

Status: ready for handoff
Repository baseline: `1f654c6fc6047cda2bb5a4107ccdaeb12ea036aa` on `feat/auto-20261128-eff72923`

Source roadmap: `plans/subsystems/config-declared-connections-roadmap.md` §7, C002
Long-term requirements: `plans/000-long-term-specification.md` §13 (provider architecture)
Applicable ADRs: `plans/adrs/ADR-0084-config-declared-provider-connections.md` (D1, D3, D5)
Primary class: **infrastructure with a capability exit**

Amended 2026-12-09 before handoff. Two scope reductions, both to avoid churn
without a contract benefit:

- `provider_connections` is renamed as a **file key** (`rename` plus `alias` on
  the existing field), not as a struct field. The field has readers in
  `crates/codegg-providers`, `crates/codegg-tui` and the root crate; renaming the
  identifier would touch all of them to change a document key.
- The `CONFIG_VERSION` bump and the v1→v2 migration step are **out of scope**.
  The serde alias makes a v1 file load unchanged, so a version bump would record
  a change no reader needs.

## 1. Objective

YAML becomes a configuration layer the reader accepts, and a top-level `connections`
section declares connections. `codegg validate` explains a bad declaration by
connection id. A new configuration file created by `codegg edit` is YAML and
contains a real starting point rather than `{}`.

Reading and validating only. Nothing in this milestone writes a declaration, and no
`/connect` path changes — those are C003.

## 2. Why this milestone is ready

- No hard dependency. It touches `crates/codegg-config` and the CLI template.
- The parser is already in the crate: `serde_norway = "0.9.42"` is a direct
  dependency of `crates/codegg-config/Cargo.toml`, and
  `crates/codegg-config/src/document.rs::parse_yaml` already wraps it with a byte
  bound (`MAX_YAML_DOCUMENT_BYTES`), a multi-document refusal and a typed error
  carrying `line` and `column`. No new dependency is required, and
  `codegg-document` is not a dependency of this crate.
- The type the declaration needs already exists locally:
  `crates/codegg-config/src/schema.rs::AuthConfig` (an inline copy, used by
  `ProviderConfig.auth`), so a declaration reuses it instead of defining a second
  auth shape. `codegg-config` has no workspace path dependency, so it may not
  reference `TlsPolicy` or `ProviderScope` from `codegg-core`; the declaration
  states those as its own field types.
- The catalog is generated from a struct literal that names every `Config` field
  (`crates/codegg-config/src/config_catalog.rs`), so a new section without a
  catalog row is a compile error rather than a stale document.
- The measured baseline: `codegg validate --config <file>.yaml` exits 1 with a
  JSON5 grammar error, and the same content as JSON5 exits 0.

## 3. Current implementation evidence

- **Discovery is JSON-only.** `crates/codegg-config/src/paths.rs::global_config_path`
  probes `codegg.jsonc`, `codegg.json`, `config.json`;
  `find_project_config` walks ancestors probing `.codegg/codegg.jsonc`,
  `.codegg/codegg.json`, `codegg/codegg.jsonc`, `codegg/codegg.json`;
  `system_config_path` names one file per platform.
- **The parse is JSON5.** `parse_config_document` runs `strip_jsonc_comments` and
  then `json5::from_str` twice — once for the document `Value`
  (`parse_document_value`, which also refuses the removed
  `search.fallback_to_builtin` key) and once typed (`parse_typed_config`).
- **The rename target is misnamed today.** `Config.provider_connections` is
  `ProviderConnectionsConfig`: eight non-`Option` numeric refresh fields, six read
  in `src/core/eggpool.rs`. It holds no connection and no credential, and its name
  is what makes `/connect` and the file look like two authorities.
- **The template is empty.** `crates/codegg-cli/src/main.rs::NEW_CONFIG_TEMPLATE` is
  four comment lines and `{}`; `edit_target_path` creates it only when the target
  does not exist.
- **One bad layer collapses the load.** `Config::load` collects every layer with
  `collect::<Result<Vec<_>, _>>` and `?`, so one parse error discards all layers,
  and `Config::load_or_default` degrades to defaults behind a `tracing::warn!`.

## 4. Invariants that must not regress

- An existing `.jsonc` or `.json` file loads exactly as it does today. No
  milestone may convert a user's file to YAML, and no implicit rewrite is offered.
- A new file is YAML; an existing file keeps its syntax (ADR-0084 D5).
- Top-level unknown keys stay ignored — the schema has no top-level
  `deny_unknown_fields` and this milestone does not add one. A **connection
  declaration** is the deliberate exception: an unknown field inside one is an
  error, because a silently ignored `endpont` yields an unusable connection.
  `ReasoningCapabilityRecord` is the existing precedent for a nested
  `deny_unknown_fields`.
- A declaration carries no revision and no timestamp (ADR-0084 D4).
- The generated catalog is regenerated, never hand-edited.
- The YAML byte bound is a typed refusal, not a truncated parse.

## 5. Scope

In: YAML discovery and parse; the `connections` schema, merge shape and validation;
the `provider_connections` → `provider_refresh` rename with a one-release alias;
`CONFIG_VERSION` and the migration; the generated catalog; the `codegg edit`
template; the validate warning for a plaintext key in a project layer.

Out: writing YAML (C003 owns the YAML edit backend, because `/connect` is its only
consumer); the materializer; the import of existing rows (C004); any table change;
any change to provider resolution order or registration keys.

## 6. Required production changes

**`crates/codegg-config/src/paths.rs` — discovery.**

Add `.yaml` and `.yml` to the four project probes and to `global_config_path`, and
add the platform system path. The order is fixed and compatibility-preserving:

```text
codegg.jsonc, codegg.json, codegg.yaml, codegg.yml, config.json
```

An existing user's effective file cannot change, because no `.yaml` existed before
this milestone. When more than one candidate exists in one layer, the first wins and
a diagnostic names the ignored file. `edit_target_path` creates `codegg.yaml` only
when the target layer holds no configuration file at all.

**`crates/codegg-config/src/paths.rs` — parse.** `parse_config_document` becomes
format-aware by extension, keeping its `(Config, Value)` return. The YAML branch
parses twice, mirroring the JSON5 two-step: once as
`StructuredValue`/`serde_json::Value` for the document, once as `Config` for typing,
so provenance keeps working and the error shape stays `ConfigError::Parse`. A file
over `MAX_YAML_DOCUMENT_BYTES` is refused with the byte bound named.

**`crates/codegg-config/src/schema.rs` — the schema.**

- `pub connections: Option<HashMap<String, ConnectionDeclaration>>`.
- The existing `provider_connections` field gains
  `#[serde(rename = "provider_refresh", alias = "provider_connections")]`. The Rust
  identifier is unchanged; only the document key moves. The alias is the
  compatibility window and is removed by a later milestone, not silently.
- `ConnectionDeclaration` with `#[serde(deny_unknown_fields)]` and fields:
  `provider_kind`, `display_name`, `endpoint`, `tls_policy`, `scope`, `auth`
  (the local `AuthConfig`), `account_id`, `enabled`. All optional except the ones
  validation requires, so a partial declaration is a validation error rather than a
  parse error.
- Trellis the shape explicitly: `tls_policy` and `scope` are string enums declared
  in this crate, because `codegg-config` may not depend on `codegg-core`.

**`crates/codegg-config/src/schema.rs` — validation.** `Config::validate` returns
one message per connection id, naming the field and the reason. It must not attempt
the layer-aware plaintext warning: `validate` sees the merged value and cannot know
which layer a key came from. That warning belongs where provenance exists —
`crates/codegg-config/src/provenance.rs` and `cmd_validate`'s per-layer pass — and
is emitted once per offending `(layer, connection id)`.

**`crates/codegg-config/src/paths.rs` — merge.** `connections` joins
`merge_option!` as `union-of-keys` with combine depth 2, matching `provider`: a later
layer adds a connection or overrides one of its fields. `provider_refresh` stays
`whole-value`. `ConnectionDeclaration` gains a field-wise `merge` so
`scripts/check_config_merge_coverage.py` sees an owner for the nested struct.

**`crates/codegg-config/src/schema.rs` — migration.** `CONFIG_VERSION` becomes `2`
and `Config::migrate` gains a v1→v2 step that moves `provider_connections` to
`provider_refresh`. `migrate_from_v0` stays as it is.

**Catalog.** `crates/codegg-config/src/config_catalog.rs` gains rows for
`connections` and `provider_refresh`; `architecture/config-catalog.md` is
regenerated with `CODEGG_UPDATE_CONFIG_CATALOG=1 cargo test -p codegg-config
config_catalog`.

**`crates/codegg-cli/src/main.rs` — the template.** `NEW_CONFIG_TEMPLATE` becomes a
YAML document: `$schema`/`version`, the dozen keys people actually change
(`model`, `small_model`, `log_level`, `theme`, `permission`, `provider`), and a
commented `connections:` example in both auth forms. The existing test that parses
the template must be updated to the new file name and must keep asserting that the
template parses.

**`crates/codegg-config/src/watcher.rs`.** `ConfigWatcher` must treat `.yaml` like
the other names, or a YAML edit stops reloading.

## 7. Ordered work packages

**WP-A — Baseline.** Record the measured YAML refusal and the current `edit`
output, and assert the JSON5 file's behaviour is unchanged by the milestone.

**WP-B — Discovery and parse.** The filename probes, the extension-driven parser
selection, the YAML two-step parse, and the byte-bound refusal. Tests per discovery
site, not only for the global path.

**WP-C — Schema.** `connections`, `ConnectionDeclaration`, the typed enums,
`provider_refresh` with its alias, the catalog rows, the regenerated catalog, and
`merge_configs` including the nested `merge`.

**WP-D — Validation.** Per-id messages, the `deny_unknown_fields` behaviour, and the
layer-aware plaintext warning in `provenance.rs` and `cmd_validate`.

**WP-E — Migration.** `CONFIG_VERSION` 2 and the v1→v2 rename, with a test that a v1
file loads, migrates and keeps its values.

**WP-F — Template and watcher.** The YAML `NEW_CONFIG_TEMPLATE`, the updated
template test, `edit_target_path` creating `codegg.yaml`, and `ConfigWatcher`
accepting the new names.

## 8. Failure, cancellation, restart, contention

- **A YAML parse error** is a `ConfigError::Parse` naming the file, the line and the
  column from `DocumentParseError`. It must not be reachable through a path that
  silently degrades: the message carries the file name so the user can find it even
  when `load_or_default` swallows the result.
- **A multi-document YAML stream** is refused (`DocumentErrorClass::MultiDocument`),
  not truncated to its first document.
- **A declaration that fails validation** does not prevent the rest of the
  configuration from loading. Validation is a report; only a parse error is fatal.
- **Restart and contention** are unchanged by this milestone: reads take no lock.
  The write path is C001's.

## 9. Compatibility and migration

- A `.jsonc` file is untouched. A `.json` file is untouched. Neither is offered a
  conversion.
- A v1 file's `provider_connections` block still applies through the serde alias,
  and the migration rewrites it in memory to `provider_refresh`. The file on disk is
  not rewritten by a load; only C001's writer can change it, and only for a key a
  surface asked to change.
- An older build reading a file that contains `connections` ignores the section
  (no top-level `deny_unknown_fields`) and keeps working from the rows, so a
  rollback degrades to today's behaviour.

## 10. Required tests

- A YAML file with a `connections` block loads and validates; the same content as
  JSON5 loads and validates identically.
- An existing JSONC fixture loads byte-for-byte as before the change (a
  before/after comparison on the parsed `Config`, not on the file).
- Two candidates in one layer: the documented one wins and the diagnostic names the
  other.
- A declaration with an unknown field fails with the field named.
- A declaration missing `endpoint` fails with the connection id and the field named.
- A plaintext credential in a project layer produces exactly one warning naming the
  layer and the id; the same key in the global layer produces none.
- A v1 `provider_connections` file migrates and keeps its eight values.
- The template parses, and its `connections` example validates when uncommented.
- `MAX_YAML_DOCUMENT_BYTES` overrun is refused with the bound named.

## 11. Required verification commands

```bash
cargo test -p codegg-config
CODEGG_UPDATE_CONFIG_CATALOG=1 cargo test -p codegg-config config_catalog
python3 scripts/check_config_merge_coverage.py
python3 scripts/check_config_provenance.py
python3 scripts/check_config_write_authority.py
cargo test -p codegg-cli
scripts/verify.sh quick
```

`scripts/verify.sh full` before a commit.

## 12. Documentation updates

- `docs/configuration.md` — the layer list gains YAML; the precedence rule and the
  ignored-sibling diagnostic; the `connections` section with both auth forms and the
  plaintext trade-off stated plainly; the note that a project-layer plaintext key is
  a key in a checkout.
- `docs/providers.md` — connections are declared in the file; `/connect` is the
  editor for that section (the write path lands in C003).
- `architecture/config.md` — the `connections` contract, its merge shape, and the
  `provider_refresh` rename.
- `architecture/config-catalog.md` — regenerated.
- `codegg.example.jsonc` — either regenerated from the catalog or replaced by a
  `codegg.example.yaml`. Whichever is chosen, the file's coverage claim must become
  true; today it documents 33 of 75 sections while `docs/configuration.md` calls it
  fully commented.

## 13. Acceptance criteria

1. A `codegg.yaml` containing a valid `connections` block loads and `codegg validate`
   exits 0 naming the file.
2. A declaration with a bad field exits 1 and names the connection id, the field and
   the reason.
3. An existing `.jsonc` file produces the same parsed `Config` as before the change.
4. `codegg edit` in an empty layer creates a `codegg.yaml` whose content parses and
   validates, and which contains a commented `connections` example.
5. `provider_connections` still works as an alias, and `provider_refresh` is the
   documented spelling.
6. `architecture/config-catalog.md` lists both new sections and is reproducible from
   the generator.
7. No file is ever rewritten in a different syntax.

## 14. Stop conditions

- `serde_norway` cannot produce a document value faithful enough for provenance, or
  it accepts a construct the parser cannot reproduce. Report it; do not switch the
  reader to a lenient mode and do not add a second YAML crate without an ADR.
- `deny_unknown_fields` on the declaration breaks
  `scripts/check_config_merge_coverage.py`'s descent. Report it: the guard may need
  an owner for the nested struct, and weakening the guard is not the answer.
- The plaintext warning cannot be produced per layer without a provenance change
  larger than this milestone. Report it and ship the warning for the global layer
  only, with the gap named — do not guess the layer from the merged value.
- Regenerating `codegg.example.jsonc` from the catalog turns out to need a YAML
  example instead. That is a documentation decision; report it.

## 15. Closure evidence required

- The WP-A baseline refusal transcript and the post-change success transcript for the
  same two files.
- Test names and results for §10, including the JSONC-unchanged comparison.
- The regenerated `architecture/config-catalog.md` diff and the command used.
- `scripts/verify.sh quick` and `full` results, labelled local.

## 16. Handoff notes

The 1 MiB YAML bound is a compatibility limit, not a design target. A configuration
file approaching it is a signal that per-model catalogs are creeping back into the
config; that belongs in a provider catalog, not in this file.

`serde_norway` is YAML-1.2-oriented but the `no`/`yes`/`on` scalar family is where
YAML parsers disagree. A declaration's booleans are `enabled: true`/`false` only, and
the schema should not accept a bare `no` as a boolean. Add the case to §10's tests
if the parser disagrees with the schema.

This crate already has its own `document.rs` boundary while `crates/codegg-document`
exists as a workspace member with a similar surface. Do not unify them in this
milestone: the duplication is recorded, not created, and unifying it is unrelated
work.
