---
name: config
description: Configuration schema, layered discovery, JSONC and YAML configuration parsing, and backward compatibility in codegg
version: 1.0.0
tags:
  - config
  - schema
  - paths
  - jsonc
  - yaml
---

# Configuration Module Guide

Operational guide for changing `crates/codegg-config/`. The full contract
lives in `architecture/config.md`; this skill covers discovery precedence,
format handling, and the backward-compatibility rules that keep existing user
config files working.

## Layout

Sources below are in `crates/codegg-config/src/`.

| Path | Purpose |
|------|---------|
| `schema.rs` | `Config` tree and accepted keys |
| `paths.rs` | Layered discovery, parsing and merge |
| `document.rs` | `DocumentFormat`, `DocumentErrorClass`, bounded `parse_yaml` |
| `encryption.rs` | Credential-store master-key resolution |
| `watcher.rs` | `ConfigWatcher` (its `WatcherConfig` is in `schema.rs`) |
| `error.rs` | `ConfigError` and `AppError` |

## Discovery Order

`resolve_config_paths()` returns low-to-high precedence (`crates/codegg-config/src/paths.rs`):

1. Existing `CODEGG_TUI_CONFIG` explicit file.
2. System: `/Library/Application Support/codegg`, `/etc/codegg`, or `%ProgramData%\codegg`; probe supported formats, fall back to `codegg.json`.
3. Global `dirs::config_dir()/codegg/`: `codegg.jsonc`, `.json`, `.yaml`, `.yml`, then `config.json`; empty editor targets use `codegg.jsonc`.
4. Project: walk upward, checking `.codegg` then `codegg` at each level; probe `.jsonc`, `.json`, `.yaml`, `.yml`.

Project search uses `std::env::current_dir()`. Workspace-bound daemon code must instead thread `ExecutionContext` (`scripts/check_daemon_cwd_usage.py`).

## Invariants

- `crates/codegg-config/src/schema.rs` owns accepted keys. Add new fields to `codegg.example.jsonc` and `architecture/config.md`.
- Config structs use `#[serde(default)]`; new fields must not be required.
- Keep `CONFIG_VERSION` at `"1"`; `Config::migrate()` handles `"0"` → `"1"`. A bump needs a migration branch and test.
- New `Config` fields need an arm in `merge_configs` (`crates/codegg-config/src/paths.rs`), the sole parsed-file path to `Config`, plus a precedence test. `scripts/check_config_merge_coverage.py` checks fields/strategies. Keep `session_panel` whole-value with `test_merge_configs_replaces_session_panel_sections_whole`.
- `repos` is an optional whole-value block (`ReposConfig`, ADR-0103 D7):
  `new_session_worktree` (`new` default, `local` override; unknown falls back
  to `new`), `new_session_branch` (default `main`), `default_repository`
  (optional project id or label). Malformed values never fail parsing — resolve
  through `ReposConfig::{new_session_worktree_kind,new_session_branch_name,default_repository_selector}`.
- `ConnectionDeclaration::merge` combines `connections` by id and field; `STRATEGY_TABLE` records depth 2. Rust field `provider_connections` serializes as `provider_refresh` and accepts the legacy alias, so keep version 1. Project literal `auth.value` warnings inspect raw documents, skip `${VAR}`, and never print values; see `architecture/config.md`.
- Route declaration validation and defaults through `ConnectionDeclaration::resolve`; layer context and defaults are defined in `architecture/config.md`.
- The declaration is the authority for a connection's definition and the catalog row is its projection. `apply_definition` (`crates/codegg-core/src/provider_connections.rs`) is the only write of the definition columns; the legacy `create` and `update` authors are test-only. `scripts/check_provider_connection_definition_authority.py` proves it.
- Preserve inert `[autoupdate]` for existing files; only explicit `codegg upgrade` runs an upgrade (`architecture/upgrade.md`).
- `shell.windows_shell` accepts `powershell`, `cmd`, `git-bash`, or `wsl`; only the raw model-shell path uses it on Windows. `None` selects native PowerShell; structured argv ignores it.
- `encrypt_provider_keys` / `decrypt_provider_keys` are no-ops (`encryption.rs`). The config crate resolves the master key; providers and MCP own encryption/decryption. `Config::load()` does not decrypt.
- `.yaml` / `.yml` use bounded, single-document `parse_yaml` (`paths.rs`; `MAX_YAML_DOCUMENT_BYTES`). Never rewrite YAML automatically; empty `codegg edit` targets use YAML, while explicit JSON/JSONC targets keep their format.
- JSONC remains supported (JSON5 plus comments); unknown top-level keys remain tolerated.

## Testing

```bash
cargo test -p codegg-config
python3 scripts/check_config_merge_coverage.py --verbose  # every Config field has a merge arm
python3 scripts/check_config_merge_coverage.py --self-test # prove the guard is sensitive
```

Merge assertions live in the `crates/codegg-config/src/paths.rs` test module
(`test_merge_configs_preserves_single_layer_sections`,
`test_merge_configs_combines_optional_sections_field_by_field`,
`test_merge_configs_replaces_default_backed_sections_whole`,
`test_merge_configs_replaces_session_panel_sections_whole`). Add to them
when adding a field; the guard proves coverage, the test pins precedence.

Storage-adjacent config tests belong with storage; see
`.opencode/skills/session-storage/SKILL.md`.

## See Also

- `architecture/config.md` — authoritative configuration contract
- `docs/dependency-maintenance.md` — workspace dependency policy and YAML compatibility
- `docs/security-semantics.md` — the `security` config block in full
- `.opencode/skills/provider-auth/SKILL.md` — `provider` / credential config
- `.opencode/skills/session-storage/SKILL.md` — `STORAGE_LAYOUT_VERSION`

## Source verification

Verified 2026-12-09 against `Config::connections`, `Config::validate`, `ConnectionDeclaration::merge`, `ConnectionDeclaration::resolve`, and the `provider_refresh` rename in `crates/codegg-config/src/schema.rs`; `ConfigLayerKind` and YAML parsing/merge in `crates/codegg-config/src/paths.rs`; `ConfigWatcher::reload_config` in `crates/codegg-config/src/watcher.rs`; and `plaintext_connection_warnings` / `STRATEGY_TABLE` in `crates/codegg-config/src/provenance.rs`; verified 2026-12-10 for the declaration-as-authority contract against `apply_definition` and `ProviderConnectionStore::materialize_declaration` in `crates/codegg-core/src/provider_connections.rs` and `reconcile_once` in `src/core/eggpool.rs`; see `architecture/config.md` and `architecture/provider.md`. Checked 2026-12-19 for the optional `repos` block against `ReposConfig` and its accessors in `crates/codegg-config/src/schema.rs`, `codegg.example.jsonc`, and `architecture/config-catalog.md`; checked 2026-12-22 for the fresh-profile global filename against `global_config_path` in `crates/codegg-config/src/paths.rs` and JSONC preference writes in `crates/codegg-config/src/config_write.rs`.
