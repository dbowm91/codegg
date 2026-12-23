# Workorder 9 Bug Hunt Milestone H005 — Closure Status

Status: **closed** (2026-12-23)

Source implementation plan:

- `plans/implementation/workorder-9-bug-hunt/005-configuration-truthfulness.md`

Source subsystem roadmap:

- `plans/subsystems/workorder-9-bug-hunt-roadmap.md#milestone-h005--configuration-truthfulness`

Repository baseline reviewed: `fef668d44` (the worktree carries the Workorder 9 Goal 4 changes).

Implementation commits or pull requests:

- Local Workorder 9 Goal 4 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

H005 is complete. `enabled_providers` now acts as an allowlist for built-in registration, setup-catalog entries, durable connections and turn credential resolution (26). The server provider-listing paths use the same configured registration, closing the environment-only listing gap found in verification. Every other assigned key is documented as accepted-and-inert and the shipped example no longer claims an unreachable effect: `formatter` (10), `log_level` (11), `plugin` (27), `share` (28), provider connection refresh fields (29) and `enterprise` (30). Config merge coverage, example validation and focused provider/config suites pass.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| `enabled_providers` is an effective allowlist (26) | `effective_disabled_providers` excludes unlisted setup-catalog, built-in, pinned and connection providers; `register_builtin_with_config` filters registration; turn credential resolution treats exclusion as disabled; `enabled_providers_allowlist_registers_only_listed_ids`, `register_connections_skips_durable_route_outside_enabled_allowlist`, `turn_treats_allowlist_exclusion_as_disabled` | pass | Absent allowlist leaves only the explicit deny list; deny wins when an id is in both |
| Server provider listing honors the allowlist | `src/server/routes/provider.rs` and `src/server/ws.rs` call `register_builtin_with_config` | pass | Environment-only provider listings are gated by `enabled_providers` as well as daemon registration |
| `formatter` is truthful (10) | `FormatterConfig` and the field are documented as accepted-and-inert; no format tool is registered | pass | Shipped example no longer claims a reachable format effect |
| `log_level` is truthful (11) | Schema doc states tracing uses `-v` and `RUST_LOG`, and the field is inert | pass | Field remains accepted and merged |
| `plugin` is truthful (27) | `PluginSpec` and `plugin` are documented as accepted-and-inert; discovery is directory/manifest based | pass | Existing plugin scanning is unchanged |
| `share` is truthful (28) | `share` is documented as accepted-and-inert | pass | No code path reads it |
| Provider connection refresh fields are truthful (29) | `max_concurrent_refreshes` and `health_stale_after_ms` are documented as accepted-and-inert; the live policy fields are named | pass | `background_refresh`, `global_refresh_cap`, connect/read/overall timeouts and backoff remain the effective controls |
| `enterprise` is truthful (30) | `EnterpriseConfig` is documented as an accepted configuration shape for the inert key | pass | Merge and validation behavior unchanged |
| Config merge coverage, validation and guards | §4 | pass | Merge coverage 4/4; example validates |

## 3. Production implementation evidence

- `crates/codegg-providers/src/provider_core.rs`: `effective_disabled_providers` composes `enabled_providers` with `disabled_providers`; when an allowlist is present it adds every setup-catalog, built-in, pin and connection provider id not in the allowlist, and deny wins when an id appears in both. Registration and turn credential lookup both use the effective exclusion set. `ProviderRegistry::register_builtin_with_config` filters built-in registration; the empty-registry fallback now applies only when no allowlist is configured.
- `src/server/routes/provider.rs` and `src/server/ws.rs`: provider-listing paths call `register_builtin_with_config` rather than `register_builtin`, so an operator's allowlist also excludes environment-only listings.
- `crates/codegg-config/src/schema.rs`: doc comments now state which keys are accepted-and-inert (`formatter`, `log_level`, `plugin`, `share`, provider connection refresh fields, `enterprise`), document `enabled_providers` and its deny-wins composition, and name the live refresh policy fields.
- `docs/configuration.md`, `docs/providers.md`, `docs/cli.md`, `architecture/config.md` and `codegg.example.jsonc`: updated to describe the effective allowlist and the inert keys truthfully; the duplicate `plugin` bullet in `architecture/config.md` is removed.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-config --lib
cargo test -p codegg-providers --lib
cargo test -p codegg --lib -- eggpool
cargo test -p codegg --features server --lib -- ws
cargo run -q -p codegg-cli -- validate --config codegg.example.jsonc
cargo test -p codegg-cli --bin codegg the_shipped_example_config_validates
python3 scripts/check_config_merge_coverage.py
cargo fmt --check --all
git diff --check
scripts/verify.sh quick
```

### Results

- `cargo test -p codegg-config --lib`: 193 passed.
- `cargo test -p codegg-providers --lib`: 402 passed, including the allowlist registration, deny-wins, durable-connection and turn-resolution tests.
- `cargo test -p codegg --lib -- eggpool`: 71 passed.
- `cargo test -p codegg --features server --lib -- ws`: 150 passed.
- `cargo run -q -p codegg-cli -- validate --config codegg.example.jsonc`: valid, exit 0.
- `cargo test -p codegg-cli --bin codegg the_shipped_example_config_validates`: 1 passed.
- `python3 scripts/check_config_merge_coverage.py`: 4 of 4 checks passed.
- `cargo fmt --check --all`: exit 0; `git diff --check`: clean.
- `scripts/verify.sh quick`: exit 0; 151 guards passed, 0 failed.
- These are local runs on the worktree; no hosted CI run was triggered.

## 5. Invariant review

- Existing config files still parse; no field was removed and the merge tree still covers every field.
- `scripts/check_config_merge_coverage.py` passes 4/4 and `codegg validate --config codegg.example.jsonc` accepts the shipped example.
- `enabled_providers` composes with `disabled_providers`; absent allowlist means only explicit denies; deny wins when present in both.
- Provider registration and turn credential resolution both honor the allowlist; server provider listings use the same configured registration.
- No new tool surface or provider request was invented to make an inert key appear live.

## 6. Failure and recovery review

- Filtering is deterministic and configuration-local; no daemon restart, cache invalidation or concurrency change is introduced.
- A bound credential for an excluded provider is treated as disabled and never builds a provider.
- Existing invalid-config warning behavior is unchanged; no key became an error.
- The server-listing path has no separate allowlist state and uses the configured registry helper, so it cannot drift from daemon registration.

## 7. Migration and compatibility review

- No field is removed, renamed or given a new validation rule. Existing config files parse unchanged.
- Inert fields remain accepted, merged and validated as before and are now documented as inert.
- No database migration, protocol envelope or config format version change.

## 8. Security review

- `enabled_providers` restricts the provider surface, and both registration and turn credential resolution apply it so a bound credential for an excluded provider cannot construct one.
- Server environment-only provider listings now follow the same allowlist, closing a listing-path disclosure gap.
- Inert configuration documentation states no authority or secret effect; no credential or auth decision changed.

## 9. Documentation and operations

- Updated `architecture/provider.md`, `architecture/config.md`, `docs/providers.md`, `docs/configuration.md`, `docs/cli.md`, `codegg.example.jsonc` and `crates/codegg-config/src/schema.rs` to state the allowlist behavior and inert keys.
- Removed the duplicate `plugin` bullet in `architecture/config.md`.
- The shipped example validates and its regression test passes; the merge-coverage guard passes.
- `bugs.md` records the resolution status for findings 10, 11, 26, 27, 28, 29 and 30 with this evidence.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | `formatter`, `log_level`, `plugin`, `share`, provider connection refresh fields and `enterprise` remain accepted-but-inert by decision. | Configs parse and merge unchanged, but these keys have no runtime effect. | Documented as inert; implementing any of them is separate scope. |

## 11. Roadmap disposition

Milestone H005 is closed. H001–H005 are all closed in this local Workorder 9 Goal 4 pass, so the Workorder 9 bug-hunt roadmap closes and Workorder 9 Goal 4 is complete. The blocked-work audit found no registered plan whose dependency is H005, so nothing moved to `ready`.

## 12. Registry updates

- `plans/subsystems/workorder-9-bug-hunt-roadmap.md`: H005 status row closed with this closure link and roadmap status closed.
- `plans/registry.md`: Workorder 9 bug-hunt row and H001–H005 rows marked closed; this closure linked and the recently-closed row added.
- `plans/closure/workorder-9-bug-hunt/005-status.md` is the closure record.
