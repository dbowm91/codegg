# LSP IDE Surface Corrective Milestone 001 (LSPC001) — Closure Status

Status: **closed** (2026-12-22)

Source implementation plan:

- `plans/implementation/lsp-ide-surface-corrective/001-editor-surface-parity.md`

Source subsystem roadmap:

- `plans/subsystems/lsp-ide-surface-corrective-addendum.md#3-milestones`

Repository baseline reviewed: `65cc901b9d818a29c616d1ac3aae8cb33dced99c` (HEAD; worktree is dirty).

Implementation commits or pull requests:

- Local Workorder 8 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

The production scope is implemented and the LSPC001 focused acceptance evidence is present. Type-definition navigation now has both a valid `gy` read-route assertion and a returned-location regression that proves the editor opens the daemon-provided `workspace_relative_path` through `DocumentOpen`. Workspace diagnostics use the existing project diagnostics subscription, and code-action review/apply remains on the ADR-0008 carried-candidate route. Completion `additionalTextEdits`, TUI signature help, and the reference-highlight overlay remain explicitly deferred.

`scripts/verify.sh quick` ran on the final tree after LSPC002 and LSPC003: 151 guards passed, 0 failed, and `cargo check --workspace --locked` passed. The earlier conditional status is discharged.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| TypeDefinition protocol, warm-client operation, daemon dispatch, and `gy` route | `LspReadOperation::TypeDefinition`; `type_definition_for_warm_client`; `src/core/daemon_lsp.rs`; `gy_opens_the_returned_type_definition_location_through_document_open`; independent-capability test | pass | TypeDefinition capability is independent from Definition and the operation remains warm-only. |
| Returned TypeDefinition location opens through the validated locator | `crates/codegg-tui/src/commands/editor_tests.rs::gy_opens_the_returned_type_definition_location_through_document_open` | pass | Injects a ready location, presses Enter, verifies `DocumentOpen` receives `src/types.rs` rather than the display path, then verifies a successful snapshot attaches. |
| Workspace diagnostics gesture and bounded presentation | `space_capital_d_uses_the_existing_project_diagnostics_subscription`; projection and render tests in `editor_lsp.rs` and `components/editor.rs` | pass | Uses the existing project stream/pull; `space d` remains active-file diagnostics. |
| Code-action apply follows ADR-0008 | Existing change-review regression and `scripts/check_tui_editor_apply_path.py` | pass | No second apply path added. |
| Completion additional edits, TUI signature help, and reference-highlight overlay remain deferred | ADR-0021 Decision 4; the model-only signature-help arm; absence of an overlay model; this record §5 | pass — deferred as specified | No prohibited mutation or new renderer was added. |
| Required quick gate | `scripts/verify.sh quick` | pass | 151 guards passed, 0 failed, and `cargo check --workspace --locked` passed on 2026-12-22 on the final tree after LSPC003's TUI and daemon fixes. |

## 3. Production implementation evidence

- `crates/codegg-protocol/src/lsp.rs`, `crates/egglsp/src/operations/navigation.rs`, `src/core/daemon_lsp.rs`, `crates/codegg-client/src/lsp.rs`, and the TUI editor route carry TypeDefinition as a separate warm-only read.
- `crates/codegg-tui/src/commands/editor.rs` routes selected location targets through `DocumentOpen` using the optional workspace-relative locator. The new test also supplies a distinct display path to pin that boundary.
- `space D` opens a bounded workspace diagnostics view from the existing project subscription/pull; it does not add a new diagnostics LSP request. Active-file `space d` remains separate.
- Code-action apply stays on the existing ADR-0008 carried-candidate/change-review path.
- LSP/TUI guidance and the project-vocabulary/skill-budget manifests were updated with their existing conventions; generated/banked metadata was written with its designated checker.

## 4. Verification executed

### Commands run

```bash
rustfmt --edition 2021 --config skip_children=true crates/codegg-protocol/src/lsp.rs crates/egglsp/src/capability.rs crates/egglsp/src/operations/navigation.rs src/core/daemon_lsp.rs crates/codegg-client/src/lsp.rs crates/codegg-tui/src/editor.rs crates/codegg-tui/src/editor_effect.rs crates/codegg-tui/src/editor_lsp.rs crates/codegg-tui/src/commands/editor.rs crates/codegg-tui/src/commands/editor_tests.rs crates/codegg-tui/src/components/editor.rs
cargo test -q --locked -p codegg-protocol --lib -- lsp::tests
cargo test -q --locked -p egglsp --lib -- type_definition_capability_is_independent_from_definition
cargo test -q --locked -p codegg --lib -- daemon_lsp
cargo test -q --locked -p codegg-tui --lib -- lsp
cargo test -q --locked -p codegg-tui --lib -- editor
cargo build -q --locked -p codegg --features lsp-test-support --bin codegg-lsp-test-server && cargo test -q --locked -p codegg-tui --features lsp-test-support --test lsp_test_support
python3 scripts/check_lsp_service_identity.py
python3 scripts/check_first_party_skills.py --bank
python3 scripts/check_first_party_skills.py
python3 scripts/check_tui_editor_apply_path.py
python3 scripts/check_project_vocabulary.py
rustfmt --edition 2021 --config skip_children=true crates/codegg-tui/src/commands/editor_tests.rs
cargo test -q --locked -p codegg-tui --lib -- gy_opens_the_returned_type_definition_location_through_document_open
scripts/verify.sh quick
```

### Results

- Protocol LSP tests: 58 passed; independent TypeDefinition capability test: 1 passed; daemon LSP tests: 30 passed; TUI LSP tests: 78 passed; TUI editor tests: 885 passed; fake-server integration family: 25 passed.
- The newly added TypeDefinition returned-location/attachment test passed 1/1 after the fixture was corrected to use the `DocumentSnapshot` API; the earlier assertion against a nonexistent snapshot `relative_path` field failed compilation and was replaced with a snapshot-content assertion.
- Service-identity, first-party-skill, editor apply-path, and project-vocabulary checks passed. The skill-bank writer recorded 375681 bytes across 28 skills; the follow-up skill check passed.
- The Rust sources were formatted with the recorded `rustfmt` commands. A final `git diff --check` over the LSPC001 changed-file set passed after the new test was added; the new closure file was also checked for trailing whitespace. Cargo emitted non-fatal workspace metadata, deprecation, dead-code, and linker warnings in the focused run; the test passed.
- `scripts/verify.sh quick` ran on the final tree after LSPC002 and LSPC003: 151 guards passed, 0 failed, and `cargo check --workspace --locked` passed. The guard run also includes the final LSPC003 TUI/daemon changes.

## 5. Invariant review

- LSP reads remain warm-only; TypeDefinition uses its own capability and warm-client method and does not start a server.
- Location navigation is read-only. The editor trusts only the daemon-provided project-relative locator and asks `DocumentOpen` to reauthorize it; display `path` is not used as a filesystem locator.
- Workspace diagnostics stay on the existing project subscription/pull path, preserving readiness and the active-file diagnostics gesture.
- Code-action writes remain on the one ADR-0008 change-review/apply route. No completion additional edits or command execution was added.

## 6. Failure and recovery review

No new persistence, process lifecycle, cancellation, or retry mechanism was introduced. Existing typed read statuses, stale-result handling, and project diagnostics stream recovery remain in force. Invalid or absent workspace-relative targets remain display-only, and `DocumentOpen` is the authoritative open/authorization boundary.

## 7. Migration and compatibility review

TypeDefinition is an additive protocol operation. No storage schema or migration changed. Servers without the capability continue to receive the typed unsupported result. Workspace diagnostics reuses the existing stream/pull contract.

## 8. Security review

The new navigation regression distinguishes an untrusted display path from the locator sent to `DocumentOpen`. Reads remain warm-only, no frontend starts a server, diagnostics do not mutate files, and edits remain digest-bound through ADR-0008. Existing project/workspace authorization and containment are unchanged.

## 9. Documentation and operations

The LSP architecture, user-facing LSP/TUI guidance, LSP skill, project vocabulary, and skill-budget manifest were reconciled in the implementation changes. No new operator command or recovery procedure was added. LSPC003 records the live real-server receipt and the final docs reconciliation.

## 10. Unresolved findings

None for LSPC001. LSPC003 records the live receipt, its three TUI rendering fixes, and the workspace-bound diagnostics readiness fix; LSPC002's detailed closure is `plans/closure/config-declared-languages/001-status.md`.

## 11. Roadmap disposition

Closed 2026-12-22. LSPC001, LSPC002 and LSPC003 are closed; the quick gate is green and the live editor receipt is recorded under LSPC003.

## 12. Registry updates

`plans/registry.md` and `plans/subsystems/lsp-ide-surface-corrective-addendum.md` record LSPC001–LSPC003 closed.

## Source verification

**2026-12-22** — inspected the LSPC001 source files, the LSPC002/LSPC003 closure records and the receipt at `/Users/davidbowman/projects/screenshots/workorder8/receipts/lsp-live/` at head `65cc901b9` with uncommitted Workorder 8 changes; ran `scripts/verify.sh quick` (151 guards passed, 0 failed) and `cargo check --workspace --locked`.
