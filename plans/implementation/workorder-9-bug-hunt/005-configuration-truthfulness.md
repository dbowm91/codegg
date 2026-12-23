# Workorder 9 Bug Hunt Milestone H005 — Configuration Truthfulness

Status: implemented

Repository baseline: `fef668d44`

Source roadmap:

- `plans/subsystems/workorder-9-bug-hunt-roadmap.md#milestone-h005--configuration-truthfulness`

Long-term requirements:

- `plans/003-planning-process.md`

Applicable ADRs:

- None. No new runtime contract; config keys that stay accepted are documented as inert.

Primary class: polish and capability truthfulness

## 1. Objective

Fix `bugs.md` findings 10 (`formatter`), 11 (`log_level`), 26 (`enabled_providers`), 27 (`plugin`), 28 (`share`), 29 (`provider_connections.max_concurrent_refreshes` and `.health_stale_after_ms`), and 30 (`enterprise`). Every documented config key either takes effect or is explicitly marked inert, and the shipped example stops claiming an unreachable effect.

## 2. Current implementation evidence

- `formatter`: `Config::formatter` is declared, merged, validated, documented and shipped in `codegg.example.jsonc`; `src/tool/formatter.rs` is compiled but no production path calls `Formatter::new` or registers a format tool (bug 10).
- `log_level`: declared, merged, validated and shipped in the example; `crates/codegg-cli/src/main.rs` derives tracing only from `-v` and `RUST_LOG` (bug 11).
- `enabled_providers`: declared and merged next to `disabled_providers`; only `disabled_providers` is read in `crates/codegg-providers/src/provider_core.rs` (bug 26).
- `plugin`: `PluginSpec` and `config.plugin` have no reader outside `codegg-config`; plugin loading is directory/manifest-scan based (bug 27).
- `share`: validated and shipped in the example, with zero field accesses (bug 28).
- `provider_connections.max_concurrent_refreshes` and `.health_stale_after_ms`: declared and defaulted, but the refresh policy reads only `background_refresh` and `global_refresh_cap` in `src/core/eggpool.rs` (bug 29).
- `enterprise`: `EnterpriseConfig` and `config.enterprise` have no reference outside `codegg-config` (bug 30).

## 3. Invariants that must not regress

- Existing config files keep parsing; removing a field is a compatibility break and must be avoided.
- `scripts/check_config_merge_coverage.py` still passes: every field stays merged or the merge tree is updated with it.
- `codegg validate --config codegg.example.jsonc` still passes; documented shapes stay valid.
- `enabled_providers` is an allowlist that composes with `disabled_providers` as its sibling semantics state; provider registration and credential resolution must both honor it.
- No new tool surface or provider request is invented to make a dead key appear live.

## 4. Scope

### In scope

- `crates/codegg-config/src/schema.rs` doc comments and any validation text for inert keys.
- `crates/codegg-config/src/paths.rs` tests as needed (no field removal).
- `crates/codegg-providers/src/provider_core.rs` and `src/core/eggpool.rs` for `enabled_providers` and provider refresh fields.
- `docs/configuration.md`, `codegg.example.jsonc`, `architecture/config.md` or the owning architecture document for truthful key descriptions.
- `codegg validate --config codegg.example.jsonc` check.

### Explicitly out of scope

- Implementing a new `format` tool or plugin loader.
- Wiring `log_level` into tracing initialization.
- Removing accepted config fields or changing file format.

## 5. Required production changes

- `enabled_providers`: implement the allowlist in `register_builtins_with_store` and the turn credential resolution path so a configured allowlist filters registration and lookup; when both enabled and disabled are set, disabled wins. Add tests for allowlist-only, deny-wins, and absent (all allowed).
- `formatter`: mark the field and `FormatterConfig` accepted-and-inert in `schema.rs`, `docs/configuration.md`, and `codegg.example.jsonc`; state that no format tool is registered. Remove or correct any doc link claiming a format tool exists.
- `log_level`: mark accepted-and-inert in the schema/example/docs; state that `-v` and `RUST_LOG` are the working controls.
- `plugin`: mark `PluginSpec` and the example key accepted-and-inert; state that plugin loading is directory/manifest-scan based.
- `share`: mark accepted-and-inert in schema and example; remove the misleading usage sentence.
- `provider_connections.max_concurrent_refreshes` and `.health_stale_after_ms`: mark them accepted-and-inert in `schema.rs` and correct the architecture/config claim; the live policy fields are `background_refresh`, `global_refresh_cap`, connect/read/overall timeouts, and backoff.
- `enterprise`: mark `EnterpriseConfig` accepted-and-inert in the schema; keep its merge and validation behavior.

## 6. Ordered work packages

### Work package A — Implement the one effective allowlist

Wire `enabled_providers` in provider registration and credential lookup and add focused tests.

### Work package B — Make inert keys truthful

Update schema doc comments, `docs/configuration.md`, `codegg.example.jsonc`, and `architecture/config.md` for `formatter`, `log_level`, `plugin`, `share`, `provider_connections` fields, and `enterprise`. Keep every field accepted and merged.

### Work package C — Guard and verification

Run `python3 scripts/check_config_merge_coverage.py`, `codegg validate --config codegg.example.jsonc`, focused config/provider tests, and quick.

## 7. Failure, cancellation, restart, and contention semantics

Config merge is layer-by-layer and warning-only for invalid values; no key changes to error. The `enabled_providers` filter is deterministic and absent means allowed. No daemon restart or concurrency change is introduced.

## 8. Compatibility and migration

No field is removed; accepted config files parse unchanged. Inert fields now report their actual behavior in docs and the example without changing validation or merge order.

## 9. Security review

`enabled_providers` can restrict the provider surface, so both registration and turn credential resolution must use it; a bound credential for an excluded provider must not build a provider. Inert documentation must not imply an authority or secret effect.

## 10. Required tests and verification commands

```bash
cargo test -p codegg-config
cargo test -p codegg-providers --lib -- provider_core
cargo test -p codegg --lib -- eggpool
cargo run -p codegg-cli -- validate --config codegg.example.jsonc
python3 scripts/check_config_merge_coverage.py
cargo fmt --check --all
git diff --check
scripts/verify.sh quick
```

## 11. Documentation updates

- `bugs.md` marks findings 10, 11, 26, 27, 28, 29, and 30 fixed with evidence.
- `docs/configuration.md`, `codegg.example.jsonc`, `architecture/config.md`, and `crates/codegg-config/src/schema.rs` doc comments state the actual behavior.

## 12. Acceptance criteria

`enabled_providers` has regression tests proving allowlist and deny-wins behavior; every other key is explicitly documented as accepted-and-inert with the example no longer claiming an effect; config validation, merge coverage, focused tests, and quick pass.
