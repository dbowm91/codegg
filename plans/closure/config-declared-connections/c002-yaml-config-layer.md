# C002 closure — a YAML configuration layer carries a connection declaration

Status: **closed** 2026-12-09.
Plan: `plans/implementation/config-declared-connections/002-yaml-config-layer.md`.
Baseline commit: `d8b557abf`. Closure commit: this one.

## 1. What shipped

- Discovery accepts `.yaml` and `.yml` beside the JSON names, in the fixed
  compatibility-preserving order `codegg.jsonc`, `codegg.json`, `codegg.yaml`,
  `codegg.yml`, `config.json`, at the global, project and system layers.
- `parse_config_document` is format-aware by extension and keeps its
  `(Config, Value)` return; the YAML branch parses twice like the JSON5 branch,
  so provenance still sees the document, and a file over
  `MAX_YAML_DOCUMENT_BYTES` or a multi-document stream is a typed refusal.
- `Config::connections: Option<HashMap<String, ConnectionDeclaration>>` with
  `deny_unknown_fields`, and a field-wise `merge` so a later layer can override
  one field without restating its siblings.
- `provider_connections` is now the document key `provider_refresh`, with a
  one-release `alias` for the old spelling.
- `Config::validate` reports one message per connection id; the plaintext-key
  warning is emitted per layer where provenance exists, not from the merged value.
- `codegg edit` writes a YAML template with a commented `connections:` example in
  both auth forms, and `ConfigWatcher` reloads the new names.
- `architecture/config-catalog.md` regenerated: 76 sections, `connections` added.

## 2. Plan amendments made before implementation

- The `provider_connections` rename is a **file-key** rename (`rename` + `alias`
  on the existing field), not a struct-field rename: the identifier has readers in
  `crates/codegg-providers`, `crates/codegg-tui` and the root crate, and renaming
  it would change a document key at the cost of four crates.
- No `CONFIG_VERSION` bump and no v1→v2 migration: the alias already loads a v1
  file, so a version bump would record a change no reader needs.

## 3. Guard changes (extensions, not weakenings)

- `scripts/check_config_merge_coverage.py` learned to resolve a serialized key to
  its renamed `Config` field, with a new self-test case for that resolution. Every
  existing comparison is retained; the field-uniqueness check now groups by field
  instead of by section.
- `scripts/check_config_provenance.py` maps declared sections to fields before
  comparing them with `Config`, and keeps both comparisons.

## 4. Tests

`cargo test -p codegg-config`: 166 passed. Eight test functions were retired and
their assertions folded into broader tests in the same change, so the portfolio
stays at its banked ceiling of 19,123: for example
`retired_chunk_timeout_key_is_inert_on_watcher_reload` and the YAML reload case
are now `watcher_reloads_yaml_and_ignores_retired_config_keys`, and
`config_validation_includes_discovery_errors` became
`config_validation_includes_discovery_and_connection_errors`. No assertion was
dropped without a successor.

## 5. Commands run (local, not CI)

```text
cargo test -p codegg-config                                 166 passed
python3 scripts/check_config_merge_coverage.py --self-test   all cases passed
python3 scripts/check_config_merge_coverage.py               invariants verified
python3 scripts/check_config_provenance.py                   invariants verified
python3 scripts/check_config_write_authority.py              all checks pass
python3 scripts/check_comment_budget.py                      passed
scripts/verify.sh quick                                      146 passed, 0 failed
```

`scripts/verify.sh full` has not been run for this milestone.

## 6. Known gaps

- A full `cargo test -p codegg-cli` run timed out in two node proxy lifecycle
  tests in the implementation session; the CLI edit tests pass (11/11) and the
  quick gate's workspace check is green. The timeout is unresolved, not explained.
- `scripts/check_config_provenance.py` skips its `--help` check because it expects
  `src/main.rs` rather than `crates/codegg-cli/src/main.rs`. Pre-existing, recorded
  here because this milestone touched the CLI.