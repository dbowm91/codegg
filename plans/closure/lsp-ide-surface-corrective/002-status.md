# LSP IDE Surface Corrective Milestone 002 (LSPC002) — Closure Status

Status: **closed** (2026-12-21)

Source implementation plan:

- `plans/implementation/config-declared-languages/001-languages-toml-and-the-language-catalog.md`

Source subsystem roadmap:

- `plans/subsystems/lsp-ide-surface-corrective-addendum.md#3-milestones`

Applicable ADR:

- `plans/adrs/ADR-0090-helix-compatible-language-configuration-contract.md` — **accepted 2026-12-11** (Option A)

Repository baseline reviewed: `65cc901b9d818a29c616d1ac3aae8cb33dced99c` (HEAD; worktree is dirty).

Implementation commits or pull requests:

- Local Workorder 8 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

LSPC002 is the same milestone as config-declared-languages M001, and its detailed closure record is `plans/closure/config-declared-languages/001-status.md`. A Helix-format `languages.toml` is loaded in three layers (compiled base, `<config>/codegg/languages.toml`, `.codegg/languages.toml`) through `crates/codegg-config/src/languages.rs`; `egglsp::catalog::LanguageCatalog` is the single authority for detection, roots, server binding, wire language-id and launch specification; `src/lsp/mod.rs::configured_service_at_root` builds the one immutable catalog at the existing construction seam; `codegg doctor lsp` reports the catalog; `LspRule::Active.extensions` is deleted; docs and `docs/languages.toml.example` match. LSPC001's `gy` / `space D` gestures and the LSPC003 live receipt use a project-declared `languages.toml` for `rust` → `rust-analyzer`. M002 and M003 remain proposed.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| R1–R12 from the implementation plan | Detailed matrix in `plans/closure/config-declared-languages/001-status.md` §2 | pass | Every row names its test or command. |
| One catalog authority and construction seam | `LanguageCatalog`; `configured_service_at_root`; `scripts/check_lsp_service_identity.py` | pass | Only `src/lsp/mod.rs` constructs the daemon service with the catalog. |
| `codegg doctor lsp` reports the catalog | `crates/codegg-cli/src/commands/doctor.rs`; `egglsp::doctor` | pass | `doctor_report_uses_the_service_catalog_and_renders_provenance_and_problems`. |
| Documentation and shipped example | `docs/LSP.md`, `architecture/lsp.md`, `docs/configuration.md`, `docs/languages.toml.example` | pass | Dated source-verification notes; skill and doc-budget guards pass. |
| Live editor proof on a declared language | `/Users/davidbowman/projects/screenshots/workorder8/receipts/lsp-live/fixtures/languages.toml`; `review.md` | pass | The receipt's project catalog declares `rust` → `rust-analyzer`; hover, definition, type definition, diagnostics and code actions are answered by real rust-analyzer 1.100.0. |
| Required quick gate | `scripts/verify.sh quick` | pass | 151 guards passed, 0 failed, and `cargo check --workspace --locked` passed on 2026-12-22. |

## 3. Production implementation evidence

- **Loader:** `crates/codegg-config/src/languages.rs` owns the typed TOML declaration grammar, base/global/project layers, merge by name, project-executable refusal and accepted-unused/unknown classification with a problems list; path helpers live in `crates/codegg-config/src/paths.rs`.
- **Catalog:** `crates/egglsp/src/catalog.rs` builds the compiled definitions and static extension data as the base layer, applies declarations, and answers detection (glob then extension), per-language roots, wire language-id and server binding. No free function answers server lookup outside it.
- **Resolution:** `crates/egglsp/src/service.rs`, `root.rs`, `client.rs` and `launch.rs` take catalog entries and owned launch specifications; the private client detector is retired.
- **Construction:** `src/lsp/mod.rs::configured_service_at_root` builds the one immutable catalog; production callers in `launch.rs`, `daemon.rs`, `run_core_stdio`, `cmd_server` and `doctor.rs` pass their existing project cwd/root. `configured_service` remains a cwd wrapper for legacy callers.
- **Schema deletion:** `LspRule::Active.extensions` is removed from egglsp and codegg-config; the formatter field stays.
- **Report:** `egglsp::doctor` reports effective file types, matching kind, server, layer provenance and loader problems; `doctor lsp` constructs the real service instead of the registry stub.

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
scripts/verify.sh quick
```

### Results

- `codegg-config`: 191 passed.
- `egglsp --lib`: 1,043 passed, 1 ignored; independent catalog filter: 8 passed.
- Root catalog construction test: 1 passed.
- `production_service_stdio`: 7 passed.
- `real_server_smoke`: rust-analyzer, Pyright and clangd 1 each passed; gopls and typescript-language-server were absent from this host and skip.
- Service identity, comment budget, first-party skills and scoped whitespace passed.
- The LSPC003 receipt (2026-12-22) supplies a live tui-test run on the same project-declared `languages.toml` with real rust-analyzer 1.100.0.
- `scripts/verify.sh quick` ran on the final tree after LSPC003: 151 guards passed, 0 failed, and `cargo check --workspace --locked` passed.

## 5. Invariant review

- **I1 one authority:** `LanguageCatalog` owns detection, server lookup, roots and launch resolution; no second extension table exists.
- **I2 no silent declaration:** project-executable refusals and accepted-unused/unknown keys are reported through the loader problems list and the doctor report.
- **I3 baseline compatibility:** with no `languages.toml` the base layer is the compiled table and tests assert existing detection/behavior.
- **I4 no project executable:** the loader refuses executable-bearing server keys in the project layer.
- **I5 one construction seam:** only `src/lsp/mod.rs` constructs the daemon service with the catalog; the guard passes.

## 6. Failure, cancellation, restart and contention

A malformed layer is reported and skipped; a refused key is dropped with the rest of the layer applying; unknown keys are reported. The catalog is immutable after construction, shared by reference with no lock on detection, and in-flight reads keep their catalog. No retry, lease or durable state is introduced.

## 7. Migration and compatibility

No storage, database or wire change. The `lsp` configuration key is unchanged; a config that states `extensions` still parses and is ignored as before. No migration is required.

## 8. Security review

The project layer cannot name `command`, `args`, `environment`, `config`, `timeout` or `required-root-patterns`. Command resolution keeps `resolve_configured_command` and `download::ensure_server_binary`. No new request, capability, descriptor, approval path or model-facing tool was created.

## 9. Documentation and operations

`docs/LSP.md`, `docs/configuration.md`, `architecture/lsp.md`, `.opencode/skills/lsp-ide/SKILL.md` and `docs/languages.toml.example` carry the declared-language contract and dated source verification. `AGENTS.md` indexes `debug.md` and the skills table; the doc budget and skill checks pass.

## 10. Unresolved findings

None for LSPC002. M002 (ordered servers/feature narrowing) and M003 (comment tokens to the editor) remain proposed and out of this closure's scope.

## 11. Roadmap disposition

LSPC002 closed 2026-12-21; LSPC001 and LSPC003 closed 2026-12-22. The LSP IDE surface corrective line is closed.

## 12. Registry updates

`plans/registry.md` records LSPC002 closed under the config-declared-languages row and the LSP IDE surface corrective row; `plans/subsystems/lsp-ide-surface-corrective-addendum.md` records LSPC001–LSPC003 closed.

## Source verification

**2026-12-22** — inspected `crates/codegg-config/src/languages.rs`, `crates/egglsp/src/catalog.rs`, `src/lsp/mod.rs`, `crates/codegg-cli/src/commands/doctor.rs`, `docs/LSP.md`, `architecture/lsp.md`, `docs/configuration.md`, `docs/languages.toml.example` and the LSPC002 detailed closure at head `65cc901b9` with uncommitted Workorder 8 changes; ran `scripts/verify.sh quick` (151 guards passed, 0 failed) and `cargo check --workspace --locked`.
