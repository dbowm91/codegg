# Config-Declared Languages Milestone 001 — Closure Status

Status: **closed** (2026-12-21)

Source implementation plan:

- `plans/implementation/config-declared-languages/001-languages-toml-and-the-language-catalog.md`

Source subsystem roadmap:

- `plans/subsystems/config-declared-languages-roadmap.md` §7, Milestone 1

Applicable ADR:

- `plans/adrs/ADR-0090-helix-compatible-language-configuration-contract.md` — **accepted 2026-12-11** (Option A)

Repository baseline reviewed: `58a98df44` (plan baseline); current changes on `feat/auto-20261217-8ab62ae2` at `65cc901b9` remain uncommitted.

Implementation commits or pull requests:

- None — no commit was requested in this worker scope.

## 1. Executive finding

M001 is complete. A Helix-format `languages.toml` is loaded in three layers
(compiled base, `<config>/codegg/languages.toml`, `.codegg/languages.toml`)
through `crates/codegg-config/src/languages.rs`; `egglsp::catalog::LanguageCatalog`
is the single authority for detection, roots, server binding, wire language-id and
launch specification; `src/lsp/mod.rs::configured_service_at_root` builds the one
immutable catalog at the existing construction seam; `codegg doctor lsp` reports
the catalog; `LspRule::Active.extensions` is deleted; docs and the shipped
`docs/languages.toml.example` match. Configuration tests (191), egglsp unit
tests (1,043 passed, 1 ignored), catalog/root/doctor tests (8), the root
catalog construction test, production service tests (7), and real-server smoke
tests for rust-analyzer, Pyright and clangd each pass. The service-identity,
comment-budget and first-party-skills guards pass. M002 and M003 remain
proposed; they are not closed here.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| R1 three layers and reported malformed layers | `crates/codegg-config/src/languages.rs`; `crates/codegg-config/src/paths.rs` | pass | `cargo test -p codegg-config`: 191 passed. |
| R2 Helix grammar and aliases | `languages.rs` typed declarations | pass | Loader tests cover grammar and problems. |
| R3 merge by name with field replacement | `languages.rs` merge; `catalog.rs` merge tests | pass | `configured_fields_replace_base_values_and_server_bindings_resolve_by_name`. |
| R4 name/language-id split | `catalog.rs` catalog language identity | pass | `language_name_and_wire_id_are_distinct_and_unlisted_languages_are_absent`; `custom_language_id_is_carried_in_server_file_type_rules`. |
| R5 glob precedence, relative prefix, case-insensitive extensions | `catalog.rs` detection | pass | `globs_precede_case_insensitive_extensions_and_relative_globs_match_nested_paths`, `helix_glob_forms_match_makefile_git_config_and_nested_workflow_paths`, `built_in_special_filenames_remain_authoritative_and_case_insensitive`. |
| R6 per-language roots over ROOT_MARKERS | `egglsp::root`; `src/lsp/mod.rs` catalog test | pass | `catalog_language_roots_drive_root_selection_and_diagnosis`; root catalog test selects the project root. |
| R7 first declared enabled server; rest reported unused | `catalog.rs` server binding | pass | Unit tests assert binding resolution; M002 owns narrowing. |
| R8 project layer cannot state executable keys | `languages.rs` loader refusal | pass | Loader tests; refusal is a report, remainder of layer applies. |
| R9 accepted-unused vs unknown classification | `languages.rs` key classification | pass | Unit tests distinguish the two reports. |
| R10 one authority | `egglsp::catalog`, `service.rs`, `root.rs`, `client.rs` | pass | `cargo test -p egglsp --lib catalog`: 8 passed; 1,043 lib tests pass. |
| R11 delete `LspRule::Active.extensions` | `crates/egglsp/src/config.rs`, `crates/codegg-config/src/schema.rs`, docs | pass | Only the LSP field removed; `FormatterRule::extensions` untouched. |
| R12 no hot reload | immutable catalog built at construction | pass | No reloader or mutable catalog state added. |
| Construction seam and service identity | `src/lsp/mod.rs::configured_service_at_root` | pass | `python3 scripts/check_lsp_service_identity.py`: one daemon catalog construction in `src/lsp/mod.rs`, reviewed set updated only for the method rename. |
| `codegg doctor lsp` constructs and reports the catalog | `crates/codegg-cli/src/commands/doctor.rs`; `egglsp::doctor` | pass | `doctor_report_uses_the_service_catalog_and_renders_provenance_and_problems`. |
| Documentation and shipped example | `docs/LSP.md`, `architecture/lsp.md`, `docs/configuration.md`, `codegg.example.jsonc`, `docs/languages.toml.example` | pass | Dated source-verification notes updated; skill metadata guard passed. |
| Real-server proof for built-in languages | `crates/egglsp/tests/real_server_smoke.rs` | pass | rust-analyzer 1, Pyright 1, clangd 1 passed; gopls and typescript-language-server absent from this host and skip. |

## 3. Production implementation evidence

- **Loader:** `crates/codegg-config/src/languages.rs` owns the typed TOML
  declaration grammar, base/global/project layers, merge by name, R8 refusal and
  R9 classification with a problems list; path helpers live in
  `crates/codegg-config/src/paths.rs`.
- **Catalog:** `crates/egglsp/src/catalog.rs` builds the compiled definitions and
  static extension data as the base layer, applies declarations, and answers
  detection (glob then extension), per-language roots, wire language-id and server
  binding. No free function answers server lookup outside it.
- **Resolution:** `crates/egglsp/src/service.rs`, `root.rs`, `client.rs` and
  `launch.rs` take catalog entries and owned launch specifications; the private
  client detector is retired.
- **Construction:** `src/lsp/mod.rs::configured_service_at_root` builds the one
  immutable catalog; production callers in `launch.rs`, `daemon.rs`,
  `run_core_stdio`, `cmd_server` and `doctor.rs` pass their existing project
  cwd/root. `configured_service` remains a cwd wrapper for legacy callers.
- **Schema deletion:** `LspRule::Active.extensions` is removed from egglsp and
  codegg-config; the formatter field stays.
- **Report:** `egglsp::doctor` reports effective file types, matching kind,
  server, layer provenance and loader problems; `doctor lsp` constructs the real
  service instead of the registry stub.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-config
cargo test -p egglsp --lib
cargo test -p egglsp --lib catalog
cargo test -p codegg --lib configured_service_loads_the_project_language_catalog_at_its_root
cargo test -p egglsp --test production_service_stdio
cargo test -p egglsp --test real_server_smoke
python3 scripts/check_lsp_service_identity.py
python3 scripts/check_lsp_service_identity.py --self-test
python3 scripts/check_comment_budget.py
python3 scripts/check_first_party_skills.py
git diff --check
```

### Results

- `codegg-config`: 191 passed.
- `egglsp --lib`: 1,043 passed, 1 ignored (worker run); independent catalog
  filter: 8 passed.
- Root catalog construction test: 1 passed (worker run).
- `production_service_stdio`: 7 passed (worker run).
- `real_server_smoke`: rust-analyzer, Pyright and clangd 1 each passed.
- Guards: service identity, comment budget, first-party skills and scoped
  whitespace passed.
- `scripts/verify.sh quick` ran on the final tree after LSPC003: 151 guards passed, 0 failed, and `cargo check --workspace --locked` passed.

## 5. Invariant review

- **I1 one authority:** `LanguageCatalog` owns detection, server lookup, roots
  and launch resolution; no second extension table exists.
- **I2 no silent declaration:** R8 refusals and R9 unused/unknown keys are
  reported through the loader problems list and the doctor report.
- **I3 baseline compatibility:** with no `languages.toml` the base layer is the
  compiled table and tests assert existing detection/behavior.
- **I4 no project executable:** the loader refuses executable-bearing server keys
  in the project layer.
- **I5 one construction seam:** only `src/lsp/mod.rs` constructs the daemon
  service with the catalog; the guard passes.

## 6. Failure, cancellation, restart and contention

A malformed layer is reported and skipped; a refused key is dropped with the rest
of the layer applying; unknown keys are reported. The catalog is immutable after
construction, shared by reference with no lock on detection, and in-flight reads
keep their catalog. No retry, lease or durable state is introduced.

## 7. Migration and compatibility

No storage, database or wire change. The `lsp` configuration key is unchanged;
a config that states `extensions` still parses and is ignored as before. No
migration is required.

## 8. Security review

The project layer cannot name `command`, `args`, `environment`, `config`,
`timeout` or `required-root-patterns`. Command resolution keeps
`resolve_configured_command` and `download::ensure_server_binary`. No new
request, capability, descriptor, approval path or model-facing tool was created.

## 9. Unresolved findings

None for M001. M002 (ordered servers/feature narrowing) and M003 (comment tokens
to the editor) remain proposed and are out of this closure's scope.

## 10. Roadmap disposition

Milestone 1 closed. M002 and M003 remain proposed and are not unblocked by this
record; LSPC001–LSPC003 (including LSPC003's live editor receipt and docs) are
closed as of 2026-12-22.

## 11. Registry updates

`plans/registry.md` records M001/LSPC002 closed and LSPC001–LSPC003 closed.

## Source verification

**2026-12-21** — inspected `crates/codegg-config/src/languages.rs`,
`crates/egglsp/src/catalog.rs`, `src/lsp/mod.rs`,
`crates/codegg-cli/src/commands/doctor.rs`, `docs/LSP.md`,
`architecture/lsp.md`, `docs/configuration.md`, and
`docs/languages.toml.example`; ran the commands above at baseline
`65cc901b9` with uncommitted changes.
