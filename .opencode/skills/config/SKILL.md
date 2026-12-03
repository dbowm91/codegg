---
name: config
description: Configuration schema, layered discovery order, JSON/JSONC parsing, and YAML frontmatter compatibility in codegg
version: 1.0.0
tags:
  - config
  - schema
  - paths
  - jsonc
---

# Configuration Module Guide

Operational guide for changing `crates/codegg-config/`. The full contract
lives in `architecture/config.md`; this skill covers discovery precedence,
format handling, and the backward-compatibility rules that keep existing user
config files working.

## Layout

| Path | Purpose |
|------|---------|
| `crates/codegg-config/src/schema.rs` | The `Config` tree — the single source of truth for every accepted key |
| `crates/codegg-config/src/paths.rs` | Layered config discovery and platform paths |
| `crates/codegg-config/src/document.rs` | `DocumentFormat`, `DocumentErrorClass`, `parse_yaml` — the markdown-frontmatter codec |
| `crates/codegg-config/src/encryption.rs` | Master-key resolution for the credential store |
| `crates/codegg-config/src/watcher.rs` | `ConfigWatcher` / config reload plumbing (`WatcherConfig` itself lives in `crates/codegg-config/src/schema.rs`) |
| `crates/codegg-config/src/error.rs` | Aggregated config error type (`ConfigError` + `AppError`) |

## Discovery Order

`resolve_config_paths()` (`crates/codegg-config/src/paths.rs`) returns
candidate files in this order, later entries layered over earlier ones:

1. `CODEGG_TUI_CONFIG` — explicit file, only if it exists (`crates/codegg-config/src/paths.rs`).
2. **System** — `/Library/Application Support/codegg/codegg.json` on macOS,
   `/etc/codegg/codegg.json` on unix, `%ProgramData%\codegg\codegg.json` on
   Windows (`crates/codegg-config/src/paths.rs`).
3. **Global** — `dirs::config_dir()/codegg/`, probing `codegg.jsonc`, then
   `codegg.json`, then `config.json`, falling back to `codegg.jsonc`
   (`crates/codegg-config/src/paths.rs`).
4. **Project** — first match walking *upward* from the cwd, checking
   `.codegg/codegg.{jsonc,json}` then `codegg/codegg.{jsonc,json}` at each
   level, stopping at the filesystem root (`crates/codegg-config/src/paths.rs`).

Note the project search calls `std::env::current_dir()`. Daemon code that is
workspace-bound must NOT do that — thread an `ExecutionContext` instead
(`scripts/check_daemon_cwd_usage.py`).

## Invariants

- **`crates/codegg-config/src/schema.rs` is the contract.** A key that is not in `crates/codegg-config/src/schema.rs` does not
  exist, regardless of what a doc or example file claims. When you add a
  field, add it to `codegg.example.jsonc` and `architecture/config.md` too.
- **Every config struct is `#[serde(default)]`.** Existing user files must keep
  loading when you add a field. Do not make a new field required.
- **`CONFIG_VERSION` is `"1"`** (`crates/codegg-config/src/schema.rs`) and `Config::migrate()`
  (`crates/codegg-config/src/schema.rs`) upgrades `"0"` → `"1"`. Do not bump it without a migration
  branch and a test.
- **A new `Config` field is invisible until `merge_configs` handles it.**
  `merge_configs` (`crates/codegg-config/src/paths.rs`) is an explicit whitelist, not a derived
  merge: `merge_option!` for scalar/`Option` fields, then hand-written arms
  for maps and nested structs. It is the **only** path from a parsed file to
  `Config` — `Config::load` and `ConfigWatcher::reload_config` (`crates/codegg-config/src/watcher.rs`) both call it — so a field with no arm is dropped for
  *every* layer, including a single config file. The setting then parses
  cleanly and silently does nothing.
  `scripts/check_config_merge_coverage.py` derives the struct's field set and
  `merge_configs`' read set and fails when they differ; it runs in
  `verify.sh quick` and CI. Adding a field still means adding a merge arm in
  the same change, plus a `crates/codegg-config/src/paths.rs` test assertion pinning the intended
  precedence. Match the existing strategy for the field's shape:
  - all-`Option` section → a `merge(&mut self, other: &Self)` field-by-field
    impl (twelve sections do this);
  - section whose fields are **all non-`Option`** (`provider_connections`,
    `deterministic_tools`) → whole-value replace, since serde bakes the
    default into the struct and a `bool`/`usize` cannot be distinguished from
    "explicitly set to the default";
  - `security` is whole-value replace **with one carry-forward**: the later
    layer's `gates.deny_critical_commands` survives when the later layer does
    not set it (`crates/codegg-config/src/paths.rs`);
  - within a field-by-field section, a **nested block replaces wholesale** —
    a later `[scheduler.queue]` overrides the whole `queue` block.
- **Inert-but-retained fields stay.** `[autoupdate]` (`crates/codegg-config/src/schema.rs`) is
  accepted and preserved but **nothing reads it**; `codegg upgrade` only runs
  on explicit invocation (see `architecture/upgrade.md`). It is deliberately
  not removed because existing user config files contain it. Document a
  retained field rather than deleting it.
- `shell.windows_shell` is optional and accepts `powershell`, `cmd`, `git-bash`,
  or `wsl`. It is consumed by the raw model-shell path on Windows only;
  structured argv does not use a shell. `None` selects native PowerShell.
- **`encrypt_provider_keys` / `decrypt_provider_keys` are no-ops**
  (`crates/codegg-config/src/encryption.rs`). The config crate owns master-key *resolution*
  only; credential encryption/decryption lives in the providers crate and
  the MCP auth store. `Config::load()` explicitly does not decrypt.
- **YAML is read-only compatibility.** `parse_yaml` (`crates/codegg-config/src/document.rs`) exists
  only to read markdown frontmatter in agents, commands, and skills, via
  `serde_norway` 0.9.42. New config and generated assets use TOML or
  JSON/JSONC. Existing YAML is never rewritten automatically.
- **JSONC is the canonical user format.** JSON5 plus comments.

## Testing

```bash
cargo test -p codegg-config
python3 scripts/check_config_merge_coverage.py --verbose  # every Config field has a merge arm
python3 scripts/check_config_merge_coverage.py --self-test # prove the guard is sensitive
```

Merge assertions live in the `crates/codegg-config/src/paths.rs` test module
(`test_merge_configs_preserves_single_layer_sections`,
`test_merge_configs_combines_optional_sections_field_by_field`,
`test_merge_configs_replaces_default_backed_sections_whole`). Add to them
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

Verified 2026-12-03 against d32161e877160c6a23bec09c594b911a6fd8b848; re-verify the symbols this skill names before relying on a line number.
