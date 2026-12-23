# Maintainability and Quality Milestone 005 — Closure Status

Status: closed

Source implementation plan:

- `plans/implementation/maintainability-quality-corrective/005-cli-decomposition-and-tui-hygiene.md`

Source subsystem roadmap:

- `plans/subsystems/maintainability-quality-corrective-addendum.md#milestone-5--cli-decomposition-and-tui-hygiene`

Repository baseline reviewed: `b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde`
Implementation baseline: `92e50d8c3`

Implementation commit:

- `fe5ed399a` — refactor(cli): split handlers into modules and clear TUI hygiene findings

## 1. Executive finding

M005 is closed. `crates/codegg-cli/src/main.rs` fell from 6,724 lines to 1,531 lines after its command handlers moved into twelve private command-family modules and its seven inline test modules moved into crate-root test module files. The `Commands`, `ToolAdvisorCommand`, `DaemonCommand`, `ConfigSubcommand`, `AuthSubcommand`, and `OutputFormat` definitions and the `main` dispatch remain in `main.rs`; no Clap flag, alias, default, help line, completion output, parse error, exit code, or output format changed. Before/after help, completion, version, parse-error, and exit-code captures are byte-identical, and all 61 CLI test identities (44 unit and 17 integration) are unchanged and pass.

The 330 editor tests moved to `commands/editor_tests.rs` through the existing `#[cfg(test)] #[path = ...] mod tests;` pattern with identical test identities and a passing 330-test module run. Historical planning commentary and milestone references were rewritten as present-tense invariants in the named TUI comment hotspots, and the duplicated keybinding table in `input.rs` now points to `architecture/tui.md`. Projection and terminal ignored results now have explicit best-effort or failure dispositions with tests at the callsites; the stale `GitSidebarState` dead-code allowance was removed after confirming production callers, and the documented public `PluginUiRenderer` compatibility alias was retained after a workspace reference search.

Because the extracted test modules are separately compiled module files rather than inline module bodies, the shared Rust scanner now recognizes a leading exact `#![cfg(test)]` file gate; the extracted test files carry that gate. Three guards that hardcoded `main.rs` now read the moved doctor, daemon, and exec modules, and the execution-ownership manifest classifies the moved `edit` spawn site under the same owner. Every affected guard self-test passes, and `scripts/verify.sh quick` passed all 149 plain guards. No wire, storage, schema, configuration, authorization, or user-visible contract changed, and no ADR was required. `scripts/verify.sh scoped`, `scripts/verify.sh full`, hosted CI, and push were not run under workorder 3's local quick-iteration rules.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| CLI `main.rs` delegates to focused command-family modules with unchanged flags/help/output/error semantics | `commands/{providers,sessions,tool_advisor,edit,doctor,config,remote_auth,completions,exec,launch,research,daemon}.rs` and `commands/mod.rs`; `main.rs` retains the Clap definitions and dispatch; `/Users/davidbowman/projects/screenshots/workorder3/m005/{before,after}` `help.diff` and `completions.diff` are zero lines; parse-error stdout/stderr and exit codes 2, 2, 1 are byte-identical | pass | `main.rs` 6,724 → 1,531 lines; 40 help files captured, including four intentional missing/feature-gated subcommand errors that match before and after |
| Exact CLI test identities remain stable and verify the same behavior | `cargo test -p codegg-cli -- --list` before/after sorted diff is empty (61 identities); `cli_tests/*.rs` are declared at crate root with `#[path]` | pass | 44 unit + 17 integration tests pass |
| Editor tests move to a nearby module with same registration/fixtures | `commands/editor.rs` declares `#[cfg(test)] #[path = "editor_tests.rs"] mod tests;`; 330 test identities match before/after; `commands::editor::` 330 passed | pass | `editor.rs` 8,050 lines; `editor_tests.rs` 10,966 lines; no fixture or helper behavior changed |
| Historical/milestone comment drift removed and duplicated keybinding table replaced by canonical pointer | Rewritten comments in `input.rs`, `commands/transcript_follow.rs`, `components/dialogs/panel_manager.rs`, `commands/chat.rs`, `composer_claims.rs`, `commands/editor.rs`, and `commands/editor_tests.rs`; `input.rs` declares `architecture/tui.md` as the keybinding contract | pass | Live invariants and source citations retained; `architecture/tui.md` not edited |
| Named projection and terminal ignored results have explicit disposition and evidence | `app/project_session.rs::apply_remote_projection_envelope`; `app/mod.rs` remote event callsite; `commands/primary_projection.rs::apply_buffered_primary_envelopes`; `commands/interactive_terminal.rs::{requeue_terminal_input,requeue_terminal_resize}` and `handle_terminal_show`; `interactive_terminal.rs::resize_after_exit_is_rejected`; 8 new TUI tests | pass | No new toast; warning/debug diagnostics use the existing tracing route; `panels/terminal.rs:201` retains its already-documented best-effort discard |
| Shim/dead-code candidates resolved after reference search | `GitSidebarState` `#[allow(dead_code)]` removed; `PluginUiRenderer` re-export retained with documented public compatibility rationale | pass | Production callers confirmed in `commands/git_sidebar.rs`; alias is documented in `architecture/tui.md` and `app/mod.rs` |
| Affected tests, format, boundaries, and guards pass within local quick scope | CLI 44+17 pass; `tui_render` 126 pass; focused TUI tests pass; `scripts/verify.sh quick` 149 guards pass; guard self-tests pass; `cargo fmt --all -- --check` exit 0; scoped/full not run | pass within recorded scope | One transient module run had two environment-sensitive terminal clear failures; both passed individually and 48/48 passed in three reruns |
| No wire/storage/config/authorization change; rollback is source revert | Only CLI/TUI source, test files, banked manifests, one execution-ownership site, and four guard/scanner updates changed; `TuiCommand` and storage version 105 unchanged | pass | No ADR, migration, catalog, or user doc change |

## 3. Production implementation evidence

### CLI module move inventory

| Module | Lines | Moved content |
|---|---|---|
| `crates/codegg-cli/src/main.rs` | 1,531 | Clap definitions (`Cli`, `Commands`, subcommand enums, `ExecutionPolicyArgs`, `OutputFormat`), `main` parsing/tracing/dispatch, `initialize_memory_store`, `root_after_help`, `verbosity_log_level`, module declarations and root `use` globs |
| `commands/mod.rs` | 12 | Declares the twelve `pub(crate)` command-family modules |
| `commands/providers.rs` | 172 | `cmd_providers`, model-provider entry/heading helpers, connection-import command and report |
| `commands/sessions.rs` | 283 | `cmd_sessions`, `cmd_launch`, `cmd_session_view`, `SessionExport`, `cmd_export`, `cmd_import` |
| `commands/tool_advisor.rs` | 202 | `cmd_tool_advisor` and its status/data handlers |
| `commands/edit.rs` | 417 | Editor fallback/probing, command splitting, template selection, target resolution, `cmd_edit` |
| `commands/doctor.rs` | 371 | `cmd_doctor`, provider/credentials/session-ledger reports, installation report, deterministic tools report, `list_mcp_servers`, `list_lsp_diagnostics`, `cmd_completions` adjacent helpers are not here (see `completions.rs`) |
| `commands/config.rs` | 93 | `ConfigShow`, `config_show`, effective-value rendering, exit handling, `cmd_config` |
| `commands/remote_auth.rs` | 81 | `cmd_remote` and `cmd_auth` |
| `commands/completions.rs` | 45 | `cmd_completions` |
| `commands/exec.rs` | 305 | `cmd_exec`, `run_single_shot`, project-id and CLI turn-session helpers |
| `commands/launch.rs` | 620 | `launch_tui` |
| `commands/research.rs` | 167 | `cmd_research` |
| `commands/daemon.rs` | 820 | `resolve_endpoint`, scratch report fetch/print and formatters, `cmd_daemon_attach`, `run_daemon`, `run_core_stdio` |

Handlers and associated private types that were root-private became `pub(crate)`; `SessionExport` fields and `ConfigShow` fields are `pub(crate)` only because the crate-root test modules read them. `main.rs` glob-imports the command modules, so call sites and dispatch arms keep their shapes. `cmd_attach` and its `#[cfg(feature = "server")]` gate, `cmd_server`, and the platform-gated pid helpers remain in `main.rs` with their feature gates intact.

### CLI test module move inventory

| Test module file | Lines | Identity prefix kept |
|---|---|---|
| `cli_tests/cli_surface_tests.rs` | 590 | `cli_surface_tests::*` |
| `cli_tests/edit_command_tests.rs` | 250 | `edit_command_tests::*` |
| `cli_tests/model_listing_tests.rs` | 54 | `model_listing_tests::*` |
| `cli_tests/output_format_tests.rs` | 22 | `output_format_tests::*` |
| `cli_tests/session_ledger_report_tests.rs` | 90 | `session_ledger_report_tests::*` |
| `cli_tests/shipped_sample_tests.rs` | 16 | `shipped_sample_tests::*` |
| `cli_tests/single_shot_ledger_tests.rs` | 636 | `single_shot_ledger_tests::*` |

Each test module remains declared at crate root (`#[cfg(test)] #[path = "cli_tests/<name>.rs"] mod <name>;`), so `use super::*` still resolves to the crate root and no test identity acquired a module prefix. Each file carries `#![cfg(test)]` because the shared scanner masks inline `#[cfg(test)] mod` bodies, not separately compiled module files.

### Guard and manifest follow-through

| Surface | Change | Why it does not weaken the guard |
|---|---|---|
| `scripts/rust_test_scan.py` | `production_view` and `production_mask` treat a module file whose leading inner attribute is an accepted test gate (`cfg(test)`, or the caller's gate predicate such as the TUI's `cfg(all(test, ...))`) as test-only; `production_mask` keeps length and newline count | The file gate is real Rust compilation semantics for the extracted module files; a compound `#![cfg(any(test, unix))]` is still production by default and is locked by a new scanner self-test |
| `scripts/check_request_ledger_writers.py` | `DOCTOR` reads `crates/codegg-cli/src/commands/doctor.rs` | The doctor handler and its `ledger_health()` diagnostic moved there; the one-writer, bound, ordering, migration, and production-consumer checks are unchanged |
| `scripts/check_scratch_reclaim_invariants.py` | `MAIN_RS` reads `crates/codegg-cli/src/commands/daemon.rs` | `scratch_refusal_name` moved with the daemon report helpers; taxonomy/mirroring checks and all label expectations are unchanged |
| `scripts/check_headless_workspace_registry_binding.py` | `run_source` reads `crates/codegg-cli/src/commands/exec.rs` | `cmd_exec`/`run_single_shot` moved there; the constructor, path-policy, and workspace-id checks are unchanged |
| `docs/execution-ownership.toml` | Added `[[site]]` for `crates/codegg-cli/src/commands/edit.rs`, owner `standalone_compat` | The existing `edit` spawn moved from `main.rs` to `commands/edit.rs`; the same owner and interactive-session rationale apply, and no new spawn or authority was added. The existing `main.rs` entry is retained. |

### TUI hygiene and disposition inventory

| Surface | Before | After | Evidence |
|---|---|---|---|
| Editor tests | inline `#[cfg(test)] mod tests { ... }` in `commands/editor.rs` | `commands/editor_tests.rs` declared with `#[cfg(test)] #[path = "editor_tests.rs"] mod tests;` | 330 identities match; 330 passed |
| `commands/editor.rs`, `commands/editor_tests.rs` | Historical milestone/roadmap prose | Present-tense invariants (12 historical comments rewritten in `editor.rs`, 18 in `editor_tests.rs`) | Live behavior unchanged; comment guard passes |
| `input.rs` | Duplicated default keybindings table and historical clauses | Pointer to `architecture/tui.md` as the only normative table; Insert-mode and config notes retained; seven history clauses trimmed | `architecture/tui.md` authoritative and unchanged |
| `commands/transcript_follow.rs`, `components/dialogs/panel_manager.rs`, `commands/chat.rs`, `composer_claims.rs` | Historical/planning commentary | Present-tense invariants and existing live-set/claim-table rules | Comment guard passes |
| Remote projection event | `RemoteTuiMessage::ProjectionEvent` applied result and ignored non-applied outcomes in `app/mod.rs` | `App::apply_remote_projection_envelope` applies and returns `ControllerApplyOutcome`; callsite consumes it and debug-logs non-applied outcomes; `ResyncRequested`, `ScopeMismatch`, and `Error` warn at the app boundary | `remote_projection_event_reports_rejection_without_claiming_success`, `remote_projection_event_reports_resync_request` (2 passed) |
| Buffered primary projection | Buffered envelopes applied in a loop with `let _ =` and no overflow/rebuild action | `apply_buffered_primary_envelopes` returns whether resync was requested; `ResyncRequested` warns and triggers `start_subscription` rebuild alongside overflow; scope/error outcomes warn | `buffered_envelope_resync_is_propagated_not_dropped`, `buffered_envelope_for_unknown_subscription_is_rejected_without_resync` (2 passed) |
| Terminal input requeue | Two ignored `queue_input` results after no-core refusal and `begin_input` failure | `requeue_terminal_input` preserves bytes on `NotLive`/`UnknownHandle` at debug and warns on unexpected `TooLarge`; no new toast | `a_refused_flush_on_a_detached_terminal_drops_bytes_without_claiming_the_slot` (1 passed) |
| Terminal resize requeue | Ignored `queue_resize` after no-core refusal | `requeue_terminal_resize` preserves geometry on `NotLive`/`UnknownHandle` at debug and warns on unexpected `InvalidSize`; no new toast | `a_refused_resize_flush_keeps_the_geometry_queued` (1 passed); `resize_after_exit_is_rejected` asserts `TerminalResizeError::NotLive("exited")` (1 passed) |
| Terminal focus on show | `let _ = focus(&shown)` | Refused focus recorded at debug; terminal still opens for reading and is not toasted | `a_refused_focus_leaves_the_terminal_open_for_reading` (1 passed) |
| `panels/terminal.rs:201` | Documented best-effort resize discard for a not-live/exited panel | Unchanged | Existing doc comment and controller `NotLive` test above |
| `GitSidebarState` | `#[allow(dead_code)]` on impl | Allow removed | Production callers in `commands/git_sidebar.rs:25,28,29,47,199,209`; compile clean; `app::state::session::tests` 6 passed |
| `PluginUiRenderer` | Public compatibility re-export | Retained | Workspace search finds only the alias declaration, `components/mod.rs` declaration, `architecture/tui.md:9114`, `app/mod.rs:652` doc reference, tests/docs; no in-tree caller needs replacement; compatibility policy for unknown external consumers not established |

## 4. Verification evidence

### CLI parity capture

Before and after captures live at `/Users/davidbowman/projects/screenshots/workorder3/m005/before` and `after`. Tool: `target/debug/codegg --help`, `<subcommand> --help`, nested help, `--version`, `completions bash`, and parse-error invocations.

- `help.diff` — 0 lines across 40 captured files; `completions.diff` — 0 lines; `version.txt` identical.
- Unknown subcommand (`codegg not-a-command`) exit 2; unknown flag (`codegg models --bogus-flag`) exit 2; missing required input (`codegg exec`) exit 1; stdout and stderr byte-identical before and after.
- Sorted test identities from `cargo test -p codegg-cli -- --list` diff — empty; 61 identities (44 unit, 17 integration).
- Editor test identities before/after — identical; 330 tests.

### Commands and results

| Command | Result |
|---|---|
| `cargo test -p codegg-cli` | 44 unit passed, 0 failed; 17 integration passed, 0 failed |
| `cargo test -q -p codegg-tui --test tui_render -- tui_render` | 126 passed, 0 failed |
| `cargo test -q -p codegg-tui --lib commands::editor::` | 330 passed, 0 failed |
| `cargo test -q -p codegg-tui --lib commands::primary_projection::tests` | 2 passed, 0 failed |
| `cargo test -q -p codegg-tui --lib app::projection_adoption_tests::remote_projection_event` | 2 passed, 0 failed |
| `cargo test -q -p codegg-tui --lib commands::interactive_terminal::tests` | 48 passed, 0 failed on three consecutive reruns (one earlier combined run reported 46 passed/2 failed on `clear_*` tests; both pass individually) |
| `cargo test -q -p codegg-tui --lib interactive_terminal::tests::resize_after_exit` | 1 passed |
| `cargo test -q -p codegg-tui --lib app::state::session::tests` | 6 passed |
| `cargo test -q -p codegg-tui --lib commands::presence::` / `commands::observe::` | 2 passed / 10 passed |
| `cargo test -p codegg-tui --test command_route -- command_route` | Not run: this tree has no `command_route` family (`crates/codegg-tui/tests` holds `core_daemon`, `frontend_parity`, `interactive_process_attach_resume`, `lsp_test_support`, `security_permission`, `server_feature`, `tui_render`) |
| `cargo fmt --all -- --check` | exit 0 |
| `scripts/verify.sh quick` | passed: 149 plain guards in 85.9 s; includes format, budget, boundary, legibility, planning, documentation, skill, and test-portfolio checks |
| Guard self-tests: `rust_test_scan.py`, `check_session_replay_fixtures.py`, `check_request_ledger_writers.py`, `check_agent_identity_literals.py`, `check_tui_effect_registration.py`, `check_headless_workspace_registry_binding.py`, `check_scratch_reclaim_invariants.py`, `check_execution_ownership.py` | all pass |
| `python3 scripts/check_test_ownership.py` | pass |
| `python3 scripts/measure_overview_counts.py` / `measure_test_portfolio.py` | `codegg-core` modules 65, integration test files 307, guard scripts 141/121, storage layout 105; test functions 19,651 (`tests/` 4,072 · `src/` 5,698 · `crates/` 9,881) |
| `scripts/verify.sh scoped` | Not run: local quick-iteration rule; scoped selection widens through `.inc`/doc paths, while quick and affected families cover this change |
| `scripts/verify.sh full`, hosted CI, push | Not run per workorder 3 local-only rules |

Budget writers were used only in their sanctioned direction: `python3 scripts/check_comment_budget.py --bank` banked 1,664 files / 144,040 comment lines / 1,288,126 words / ratio 0.1243, and `python3 scripts/check_test_portfolio.py --bank --reason "M005 adds 8 TUI projection-adoption and interactive-terminal outcome tests required by the plan; no existing test is retired"` raised the ceiling 19,643 → 19,651. Both guards pass afterward.

## 5. Invariants and behavior detail

- **CLI surface.** Clap derives and attributes stayed on the original definitions; only handler bodies moved. The `main` match remains exhaustive, with the same feature-gated arms, `--cwd` ordering, tracing subscriber branches, `run_single_shot`, and TUI fallback. Help, completions, version, parse failure, and exit behavior are byte-identical.
- **Initialization order.** Module extraction is a compile-time layout change; no static initializer or startup sequence was reordered. `initialize_memory_store`, tracing setup, daemon bootstrap, and TUI `prepare_startup_panels` keep their original call order.
- **Test registration.** Crate-root `#[path]` declarations keep `super` as the crate root and preserve every test name and fixture resolution. Editor test extraction keeps `super` as `commands::editor`, preserving `use super::*` and the existing fixtures.
- **Visibility.** Handlers and helper types are `pub(crate)` only so the crate-root caller and crate-root test modules can name them; no `pub` export was added to the binary crate.
- **Ignored-result behavior.** Projection `Applied`/`Duplicate`/`Reconciled` remain normal; `ResyncRequested` warns and buffered resync now rebuilds the subscription; `ScopeMismatch`/`Error` warn without claiming success. Terminal transient requeues preserve bytes and geometry for closed/stale handles, unexpected size/payload errors warn, and no ignored failure is turned into success. Terminal show focus remains best effort and does not close the view.
- **Authority.** No command catalog, authorization descriptor, daemon request, wire frame, storage table, or provider routing changed. The `edit` spawn site keeps its existing interactive terminal-session classification.

## 6. Failure and recovery review

- **CLI refusals.** `cmd_validate`, `cmd_config`, `cmd_edit`, connection import, and daemon stop/start error branches moved verbatim; the parse/exit fixtures and CLI unit tests confirm refusals still exit with the same codes and text.
- **Projection stale/resync.** Unknown-subscription envelopes remain rejected (`ControllerApplyOutcome::Error`) without claiming success and without a resync request; protocol-version mismatch produces `ResyncRequested`, increments `resync_request_count`, and now warns and starts a subscription rebuild rather than being dropped.
- **Terminal races.** Input and resize requeues distinguish `NotLive`/`UnknownHandle` (stale attachment, preserve queued data/geometry) from `TooLarge`/`InvalidSize` (unexpected invariant breach, warning). `apply_detached` retains pending input/resize; `apply_terminated` clears them; `resize_after_exit` is rejected with `TerminalResizeError::NotLive("exited")`; `input_after_exit` is rejected.
- **Focus.** A refused focus on a still-attaching or exited terminal opens it for reading without a toast; the debug event records the refusal.
- **Daemon lifecycle.** `run_daemon`, `cmd_daemon_attach`, and `run_core_stdio` bodies are unchanged; the daemon ownership tests and binary parse/error checks pass.
- **Cancellation.** No async task, scheduler, or cancellation path changed in the moves; the TUI terminal helpers remain synchronous queue operations.

## 7. Migration and compatibility review

No schema migration, storage table, storage layout version, protocol DTO, wire payload, configuration key, or command catalog changed. The CLI modules are private (`pub(crate)`) inside the binary package, and the CLI test modules stay at crate root with the same names. `SessionExport` and `ConfigShow` are internal types made crate-visible for crate-root tests, not serialized contracts beyond their existing derives. `PluginUiRenderer` remains a public re-export; it was not removed because workspace search found no in-tree replacement caller and external compatibility policy has not established that the alias is dead. `GitSidebarState` lost only a dead-code allowance, not an API. Rollback is a source revert of `fe5ed399a`; no data migration is needed.

## 8. Security review

No authorization, authentication, policy, or daemon-execution ownership changed. The `edit` subprocess spawn moved from `main.rs` to `commands/edit.rs` and is recorded in `docs/execution-ownership.toml` under the existing `standalone_compat` interactive-session classification; no new spawn or command execution was introduced. The `--standalone` and daemon bootstrap paths remain in the CLI, and no direct ToolBroker bypass was added. The projection and terminal changes add only existing tracing diagnostics and no new toast; no secret-bearing data was logged. The shared scanner change narrows test-file detection to real exact file-level `cfg(test)` gates (or the caller's explicit test gate) and keeps compound gates in production. `scripts/check-core-boundary.sh` passes, and no Cargo dependency or feature changed.

## 9. Documentation and operations

- `architecture/tui.md` remains the only normative keybinding table and was not edited; `input.rs` now points at it.
- `architecture/overview.md`: *Test functions* row moved 19,643 → **19,651** (`tests/` 4,072 · `src/` 5,698 · `crates/` 9,881); a dated 2026-12-18 (maintainability M005) entry was appended recording that no production module, guard count, integration test file, storage schema, or wire DTO changed. Earlier entries were left untouched.
- `docs/comment-budget.toml` was written only by `check_comment_budget.py --bank`; `docs/test-portfolio.toml` only by `check_test_portfolio.py --bank --reason ...`; neither was hand-edited.
- `docs/execution-ownership.toml` gained the moved `commands/edit.rs` site with the existing owner.
- No user-facing guide, architecture contract, ADR, or skill changed; the CLI surface and TUI interaction did not change. Goal 7 skill review remains separate.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | One combined `commands::interactive_terminal::tests` run reported two failures (`clear_on_a_detached_view_clears_locally_without_a_false_refusal`, `clear_preserves_the_sequence_cursor`); both passed individually and the module passed 48/48 in three consecutive reruns. | Suggests an existing process-global environment/order interaction in the terminal tests rather than an M005 regression; the modified sites are covered by their own focused tests. | Track in the terminal test isolation work; do not fold into M005. |
| low | `scripts/verify.sh scoped`, `scripts/verify.sh full`, hosted CI, push, and a fresh full TUI library sweep were not run in this local iteration. | Residual cross-suite risk beyond the quick gate, `codegg-cli`, `tui_render`, editor 330, and focused TUI tests remains. | Run the pre-merge scoped/CI gate outside workorder 3's local rules. |
| low | The plan's `command_route` test family does not exist in this tree; the affected CLI parity and TUI render/focused tests were run instead. | The stated verification command could not select a family; coverage is bounded to existing families. | Reconcile plan §11 naming in the next planning pass if a route family is introduced. |
| low | `PluginUiRenderer` has no in-tree callers beyond the compatibility re-export and documentation; deletion would depend on external compatibility policy. | Public alias remains in the tree. | Re-audit before any removal; current evidence does not prove external consumers are absent. |
| low | Guard path updates (`check_request_ledger_writers`, `check_scratch_reclaim_invariants`, `check_headless_workspace_registry_binding`, `docs/execution-ownership.toml`) follow moved CLI modules; any external tooling that hardcoded `main.rs` would need the same path update. | In-repo guards and self-tests pass. | Keep module paths in the manifest/guards in step with future CLI moves. |

## 11. Roadmap disposition

M005 is closed. M001, M002, M003, and M004 were already closed; M006 (dialog type single-source map) remains ready for handoff. This closure creates no new hard dependency and unblocks nothing by itself. All six milestones must still be closed before the maintainability roadmap completion definition is met.

## 12. Registry updates

- `plans/registry.md` — maintainability roadmap row updated to show M001–M005 closed 2026-12-18 (M005 implementation `fe5ed399a`) and M006 ready for handoff; M005 implementation row marked closed 2026-12-18 with closure link; dated changelog entry appended under Source verification.
- `plans/subsystems/maintainability-quality-corrective-addendum.md` — milestone status table row 5 changed to closed 2026-12-18 with closure record link and implementation commit; dated source verification entry appended; M006 remains ready for handoff.
- `plans/implementation/maintainability-quality-corrective/005-cli-decomposition-and-tui-hygiene.md` — status updated to `closed 2026-12-18 — closure plans/closure/maintainability-quality-corrective/005-status.md` with a dated source verification entry.

## Source verification

2026-12-18 — verified at implementation commit `fe5ed399a` against implementation baseline `92e50d8c3` and review baseline `b8cb8e4d6` by inspecting `crates/codegg-cli/src/main.rs`, `commands/*.rs` and `cli_tests/*.rs`, `commands/editor.rs`, `commands/editor_tests.rs`, `input.rs`, the named TUI comment/disposition sites, `app/project_session.rs`, `app/mod.rs`, `commands/primary_projection.rs`, `commands/interactive_terminal.rs`, `interactive_terminal.rs`, `panels/terminal.rs`, `app/state/session.rs`, `commands/git_sidebar.rs`, `components/plugin_renderer.rs`, `scripts/rust_test_scan.py`, the four guard/manifest files, `architecture/overview.md`, `docs/comment-budget.toml`, and `docs/test-portfolio.toml`, and by running the CLI parity captures, CLI and editor test-identity comparisons, affected CLI/TUI tests, guard self-tests, `scripts/check_test_ownership.py`, `scripts/verify.sh quick`, `cargo fmt --all -- --check`, and the planning/document/skill/legibility/boundary/budget guards recorded in §4.
