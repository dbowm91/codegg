# LSP IDE Surface Corrective Milestone 003 (LSPC003) — Closure Status

Status: **closed** (2026-12-22)

Source implementation plan:

- `plans/implementation/lsp-ide-surface-corrective/003-live-editor-receipt-and-documentation.md`

Source subsystem roadmap:

- `plans/subsystems/lsp-ide-surface-corrective-addendum.md#3-milestones`

Applicable ADRs:

- `plans/adrs/ADR-0056-daemon-lsp-command-and-runtime-control-surface.md`
- `plans/adrs/ADR-0012-native-lsp-read-surface-delivery-and-authorization.md`
- `plans/adrs/ADR-0090-helix-compatible-language-configuration-contract.md`
- `plans/adrs/ADR-0021-native-editor-completion-read-and-local-edit.md` (deferred completion edits)
- `plans/adrs/ADR-0008-lsp-preview-apply-authorization-and-runtime-ownership.md` (code-action apply)

Repository baseline reviewed: `65cc901b9d818a29c616d1ac3aae8cb33dced99c` (HEAD; worktree is dirty).

Implementation commits or pull requests:

- Local Workorder 8 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

LSPC003 is complete. The live tui-test receipt at `/Users/davidbowman/projects/screenshots/workorder8/receipts/lsp-live/` ran `2026-12-22T13:11:48Z`–`13:12:24Z`, exited 0, and captured eleven text frames plus eleven PNG screens against the final binary (`target/debug/codegg`, SHA-256 `bb0a41a7ee42f390cc30a0fcbdba1fc8e3b7b6f1afd223118fc526d8774ce5ee`, mtime `2026-12-22T13:11:45Z`). The language server is a real `rust-analyzer 1.100.0 (0ef1bc386 2026-11-09)`, not a fixture; the driver is `driver/run-lsp-live.sh` (SHA-256 `c0c5938b7d1bac7b9bc52e9f9c83a399a12ca9a49725a8a8e1be2ac235d39b77`); the project catalog is the receipt fixture `languages.toml` (SHA-256 `beb5931fb4eb5ac9240e8e0e29eb3140ca33fd736d2e3f3a612d0af2873bb44a`) under isolated runtime root `/private/tmp/lsp-live`; no model turn was sent.

Every PNG was read and the review is recorded in `review.md`. Three TUI rendering defects were found in earlier iterations and fixed with regression tests before recapture: multi-line diagnostic messages losing their separator, a narrow diagnostics title clipping `Esc close`, and hover markdown fences drawn literally. Two state defects found while driving the same surfaces were fixed with regressions: workspace-bound diagnostics staying `NotReady` without a session, and ambient semantic-token refresh closing an open LSP panel. `docs/LSP.md`, `architecture/lsp.md`, `architecture/tui.md` and `.opencode/skills/lsp-ide/SKILL.md` carry dated source verification. `scripts/verify.sh quick` passed (151 guards, 0 failed) and `cargo check --workspace --locked` passed.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Receipt package at `receipts/lsp-live/` | `driver/run-lsp-live.sh`, `fixtures/{codegg.jsonc,languages.toml,lib.rs,types.rs}`, `provenance.txt`, `captures.log`, `logs/driver.log`, `review.md`, `text/`, `screens/` | pass | Driver exit 0, `LSP live receipt PASS`; eleven phases; provenance pins HEAD, binary, driver, catalog, rust-analyzer and `tui-test 0.1.1`. |
| Hover, definition, type definition, and Enter opening the target | `text/02-hover.txt`, `03-definition.txt`, `04-type-definition.txt`, `05-type-definition-opened.txt` | pass | Hover rows `lspdemo`, `pub fn make() -> Widget`; definition `lib.rs:5`; type definition `types.rs:1`; Enter opens `src/types.rs` with `lib.rs` retained. |
| Active-file and workspace diagnostics | `text/06-active-diagnostics.txt`, `07-workspace-diagnostics.txt` | pass | `space d` shows `current` with five spaced entries and the selected `>` row; `space D` shows project-relative `src/lib.rs:22:20` rows. |
| Code-action preview, `/lsp servers` and `/panels` LSP entry | `text/08-code-actions.txt`, `09-lsp-servers.txt`, `10-panels-manager.txt` | pass | Code actions list ready actions; `rust-analyzer: ready gen=1 pending=0 documents=1`; Panels lists hosted side panels (`22/36`). |
| Visual review at default and narrow width | `screens/01…11`, `screens/11-narrow-diagnostics.png`, `review.md` | pass | Eleven frames read; 80-column frame uses compact title ` Diagnostics · Enter jump · r · Esc ` and keeps the editor route visible. |
| Named visual issues fixed with regressions | `single_line_diagnostic_message`, `hover_lines`, `EditorWidget::lsp_panel_title`; tests `multi_line_diagnostic_messages_flatten_to_one_spaced_line`, `hover_markdown_fences_become_plain_rows`, `a_narrow_lsp_panel_uses_the_compact_title_so_escape_stays_visible` | pass | Final frames reflect all three fixes. |
| Workspace-bound diagnostics without a session | `DiagnosticsTarget`, `workspace_diagnostics_target`, `diagnostics_targets`, `publish_changed_diagnostics` in `src/core/daemon_lsp.rs`; test `a_bound_workspace_publishes_without_a_session_unless_a_session_covers_it` | pass | Bound local workspaces with a warm client are targets; a session covering the root wins; session-less envelopes route by `project_id` through `projection_events_from_core`. |
| Ambient semantic refresh never closes an open panel | `request_editor_semantic_tokens`, `read_opens_panel`, `apply_semantic_read`; tests `a_semantic_refresh_never_closes_an_open_lsp_panel`, `closing_the_workspace_diagnostics_panel_keeps_the_editor_route` | pass | Refresh waits while a panel is open or a read is in flight; semantic responses release the shared slot without touching `panel`, `selected_index` or `preview_candidate`. |
| Docs and skill reconciled with dated source verification | `docs/LSP.md`, `architecture/lsp.md`, `architecture/tui.md`, `.opencode/skills/lsp-ide/SKILL.md`, `docs/configuration.md`, `docs/languages.toml.example` | pass | Each carries a dated verification line; skill cites symbols, not line numbers. |
| Deferred decisions remain deferred | ADR-0021 Decision 4; model-only signature help; no overlay model | pass | No completion `additionalTextEdits`, TUI signature help, or reference overlay added. |
| Required tests and guards | Focused suites and `scripts/verify.sh quick` | pass | 151 guards passed, 0 failed; workspace `cargo check --locked` passed; `cargo fmt --all -- --check` clean. |
| Closure records and parent registry/counts | `001-status.md`–`003-status.md`; `plans/registry.md`; `architecture/overview.md` counts | pass | 002 and 003 written; counts re-measured (test functions 20,243). |

## 3. Production implementation evidence

- `src/core/daemon_lsp.rs`: `DiagnosticsTarget` carries `session_id: Option<String>`; `workspace_diagnostics_target` returns `None` when a live session covers the root or the workspace has no project binding; `diagnostics_targets` adds bound local workspaces with at least one warm client; `publish_changed_diagnostics` accepts `Option<&str>` and `publish_diagnostics_once` passes `target.session_id.as_deref()`. Session-less envelopes publish `session: None` and an empty event `session_id`, and `projection_events_from_core` routes by `project_id`.
- `crates/codegg-tui/src/commands/editor.rs`: `request_editor_semantic_tokens` returns early while `EditorLspState::panel` is `Some` or a read is loading; `read_opens_panel` gates every panel assignment in `start_editor_lsp_read` and `fail_lsp_read`; `apply_editor_lsp_read` dispatches `SemanticTokens` to `apply_semantic_read` and otherwise applies and opens `ReadResult`.
- `crates/codegg-tui/src/editor_lsp.rs`: `apply_semantic_read` validates scope/request identity and releases the shared read slot without touching the panel; `bounded_diagnostic_views` flattens each message through `single_line_diagnostic_message` and bounds active-file diagnostics plus the project-wide `workspace_diagnostics` list; `hover_lines` drops fence and blank lines and bounds each row by `MAX_EDITOR_HOVER_ROW_CHARS`.
- `crates/codegg-tui/src/components/editor.rs`: `render_lsp_panel` renders the `WorkspaceDiagnostics` branch (`current`, `src/path:line:column` rows, selection, cap notice) and selects a compact title with `lsp_panel_title` when the full hint does not fit.
- `/Users/davidbowman/projects/screenshots/workorder8/receipts/lsp-live/review.md` records the eleven frames, the three visual fixes and the run history.

## 4. Verification executed

### Commands run

```bash
bash driver/run-lsp-live.sh
cargo test -p codegg --lib -- diagnostics_readiness_tests
cargo test -p codegg-tui --lib -- editor_lsp::tests
cargo test -p codegg-tui --lib -- components::editor::tests
cargo test -p codegg-tui --lib -- commands::editor::tests
cargo test -p codegg-tui --lib -- panels
cargo test -p codegg-tui --test tui_render -- debug
cargo test -p codegg-tui --lib -- a_semantic_refresh_never_closes_an_open_lsp_panel
cargo test -p codegg-tui --lib -- closing_the_workspace_diagnostics_panel_keeps_the_editor_route
cargo check -p codegg-tui
cargo fmt --all -- --check
python3 scripts/check_first_party_skills.py --bank
python3 scripts/check_test_portfolio.py --bank --reason "Workorder 8 LSPC003 regression tests: ambient semantic refresh, workspace diagnostics readiness, and panel rendering"
python3 scripts/check_project_vocabulary.py
python3 scripts/measure_overview_counts.py
scripts/verify.sh quick
```

### Results

- Receipt driver: exit 0, `LSP live receipt PASS`, eleven phases on the first attempt, eleven text frames and eleven PNG screens, `captures.log` and `provenance.txt`; binary SHA-256 `bb0a41a7…`, driver `c0c5938b…`, catalog `beb5931f…`, `rust-analyzer 1.100.0`, `tui-test 0.1.1`, provider fixture none.
- `diagnostics_readiness_tests`: 6 passed. `editor_lsp::tests`: 18 passed. `components::editor::tests`: 95 passed. `commands::editor::tests`: 380 passed. `panels`: 91 passed. `tui_render -- debug`: 8 passed. New focused tests: 1 passed each.
- `cargo check -p codegg-tui`: clean. `cargo fmt --all -- --check`: clean.
- Guards: comment budget passes after trimming new docs; vocabulary records the compact workspace title; test portfolio banked at 20,243 via its sanctioned writer; skill corpus banked at 384,443 bytes; legibility passes after trimming 44 bytes of AGENTS.md; ADR integrity, execution-ownership annotations, and audit coverage (`debug_read`, `debug_control` in `UNINSTRUMENTED_OPERATIONS`) pass.
- `scripts/verify.sh quick`: 151 guards passed, 0 failed, and `cargo check --workspace --locked` passed.
- Overview counts re-measured: only test functions changed (20,237 → 20,243; `tests/` 4,085 · `src/` 5,849 · `crates/` 10,309); all other rows matched.

## 5. Invariant review

- Every LSP read stays warm-only; no TUI gesture starts or creates a server. The receipt's real rust-analyzer came from the configured project catalog.
- Workspace diagnostics reuse the existing project diagnostics subscription/pull; the daemon now also targets bound local workspaces with a warm client under their resolved project binding.
- Semantic-token refresh is ambient: it never opens or closes a panel, never reselects a row, and never touches the held preview; explicit reads still open or fail into `ReadResult`.
- Display paths are never used as filesystem locators; location targets open through the validated locator and `DocumentOpen` remains the authorization boundary.
- Deferred decisions remain unchanged: completion `additionalTextEdits` (ADR-0021 Decision 4), TUI signature help (model-only), and the reference-highlight overlay (no overlay model).
- No guard or test was weakened; every budget manifest was written only by its sanctioned writer.

## 6. Failure and recovery review

- Workspace-bound diagnostics readiness: a bound local workspace with a warm client now publishes without a chat session; a live session covering the root still wins and the root is published once under the session's attribution; an unbound workspace is skipped; session-less events carry an empty `session_id` and route by `project_id`.
- Ambient refresh: a debounced refresh due while a panel is open waits for the surface to be free; a refresh that started before a panel opened does not close it on arrival; semantic failure leaves the document unhighlighted without opening a panel.
- An earlier phase-08 failure on binary `2293a0c6…` (`:goto 22` landed in the composer and reported `Provider '' not found.`) was not reproduced by an isolated live probe or clean reruns; it is recorded in `review.md` as an unresolved flake, not attributed to a product change.
- Existing typed read statuses, stale-result handling, and project diagnostics stream recovery remain in force.

## 7. Migration and compatibility review

No storage schema or migration changed. LSPC001's `LspReadOperation::TypeDefinition` is additive; the LSPC003 daemon/TUI changes add no protocol variant. `LspDiagnosticsEnvelope` keeps its existing shape with an empty `session_id` for session-less publishes; projection events already route by `project_id`.

## 8. Security review

Workspace diagnostics targets derive from `self.workspaces.list(false)`, the local target check, a warm client, and the daemon-resolved `workspace_project_id`; no frontend chooses the project binding. Reads remain warm-only, no frontend starts a server, and display paths are not trusted as locators. No new authorization descriptor, permission path, or model-facing tool was added.

## 9. Documentation and operations

`docs/LSP.md` (user guide), `architecture/lsp.md` (contract), `architecture/tui.md` (editor surface), and `.opencode/skills/lsp-ide/SKILL.md` describe the session-less diagnostics cadence, ambient semantic refresh, plain-row diagnostics/hover, and compact panel title with dated source verification. `docs/configuration.md` and `docs/languages.toml.example` describe the declared-language contract. `architecture/overview.md` re-measures counts and `AGENTS.md` stays within its byte ceiling.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | The earlier phase-08 failure on binary `2293a0c6…` was not reproduced in an isolated probe or clean reruns. | One non-deterministic `:goto`/composer race remains unattributed. | Recorded in `review.md`; investigate if it recurs with a captured frame. |

The pre-existing baseline failure `command_route::command_route_tests::the_models_fold_gives_each_form_its_own_kind` remains recorded in `plans/closure/tui-contextual-space-and-workspace-files/004-status.md` and `plans/closure/sessionless-ide-surface-corrective/005-status.md`; it is not caused by LSPC003.

## 11. Roadmap disposition

LSPC001, LSPC002 and LSPC003 are closed; the LSP IDE surface corrective line is closed. Completion definition met: the receipt is complete and exits 0, the visual review and fixes are recorded, docs and skill pass their guards, and the quick gate is green.

## 12. Registry updates

`plans/registry.md`, `plans/subsystems/lsp-ide-surface-corrective-addendum.md`, `plans/implementation/lsp-ide-surface-corrective/003-live-editor-receipt-and-documentation.md`, and `plans/closure/lsp-ide-surface-corrective/` record LSPC001–LSPC003 closed.

## Source verification

**2026-12-22** — inspected the receipt at `/Users/davidbowman/projects/screenshots/workorder8/receipts/lsp-live/` (`provenance.txt`, `review.md`, `captures.log`, `text/`, `screens/`), `src/core/daemon_lsp.rs`, `crates/codegg-tui/src/commands/editor.rs`, `crates/codegg-tui/src/editor_lsp.rs`, `crates/codegg-tui/src/components/editor.rs`, `docs/LSP.md`, `architecture/lsp.md`, `architecture/tui.md`, and `.opencode/skills/lsp-ide/SKILL.md` at head `65cc901b9` with uncommitted Workorder 8 changes; ran the commands in §4 including `scripts/verify.sh quick` (151 guards passed, 0 failed).
