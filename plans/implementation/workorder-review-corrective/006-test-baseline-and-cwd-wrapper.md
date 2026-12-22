# Workorder Review Corrective Milestone R006 — Test Baseline and Process-Cwd Wrapper Corrections

Status: ready for handoff

Repository baseline: `bbd7fb55b`

Source roadmap:

- `plans/subsystems/workorder-review-corrective-addendum.md#milestone-r006--test-baseline-and-process-cwd-wrapper-corrections`

Long-term requirements:

- `plans/000-long-term-specification.md#24-protocol-and-storage-requirements`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`
- `plans/002-long-term-roadmap.md#cross-phase-execution-rules`

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (read the accepted frontend-action contract; bare `/models` keeps its catalogued kind). No new ADR.

Primary class: infrastructure and polish

## 1. Objective

Repair the deterministic TUI test baseline failures, make the `frontend_parity` target compile, make the bare `/models` form honor its catalogued frontend-effect kind, and remove the cwd-anchored `configured_service` LSP wrapper.

## 2. Why this milestone is ready

The Workorder 9 Goal 1 audit confirmed all four defects at baseline `bbd7fb55b`. The tests, fixtures, catalog entries, and root-anchored LSP service constructor already exist; this milestone aligns the fixtures, the bare-form capability load, and the wrapper with those existing contracts.

## 3. Current implementation evidence

- `crates/codegg-tui/src/app/prompt_turn.rs` `session_matches_target` requires `tab.session_id == context.session_id`, `tab.workspace_id == context.workspace_id`, `tab.project_id == context.project_id`, and the session's project/workspace ids to match. `crates/codegg-tui/src/lib.rs` `make_test_app` sets `session_state.session` only (no project tab or tab binding); `socket_daemon_app_with_tab` creates and activates a tab with project/root but no `session_id`/`workspace_id`. Two `async_cmd_tests` fail deterministically: `attach_mode_with_a_remote_channel_still_uses_the_remote_input_path` and `socket_daemon_mode_never_takes_the_remote_input_path`.
- `crates/codegg-tui/src/app/modal.rs` `ensure_model_capabilities` (called while opening the model dialog) first enqueues `TuiCommand::ModelDialogConnectionsLoad` and then calls `refresh_models()` when the capability catalog is incomplete. `App::refresh_models` sends `command_route::send_command(..., "models", "refresh", "")`, so bare `/models` records a daemon `models` command. `crates/codegg-core/src/command_catalog.rs` declares the bare form `CommandKind::FrontendEffect` with no capability and the `refresh` form `CommandKind::DaemonEffect`; `crates/codegg-tui/src/command_route_tests.rs` `the_models_fold_gives_each_form_its_own_kind` asserts the bare form issues no command.
- `crates/codegg-tui/tests/frontend_parity/tui_reconstruction.inc` reads `app.sidebar.agent_runs` and `app.sidebar.run_groups`, fields no longer on `SidebarWidget`; `cargo check -p codegg-tui --test frontend_parity --locked` fails with `E0609` (two errors).
- `src/lsp/mod.rs` `configured_service` builds `std::env::current_dir().unwrap_or_default()` and calls `configured_service_at_root`; only the tests in that file call it, while production callers use `configured_service_at_root` with an explicit project directory.

## 4. Invariants that must not regress

- The S006 sessionless gate stays strict: a genuinely unbound session still refuses a prompt; the fix binds the fixtures to a coherent tab/session/workspace identity, it does not relax `session_matches_target`.
- The `async_cmd` socket path still creates a session when a truly new repo has no session; the existing `socket_daemon_new_repo_creates_a_session_instead_of_deadlocking` test stays green.
- The `models` catalog keeps the bare form `FrontendEffect` and the refresh form `DaemonEffect`; the frontend-action guard remains closed.
- The `frontend_parity` fixture mirrors the current `SidebarWidget` fields; do not add obsolete fields or change production types for the test.
- `configured_service_at_root` remains the production entry point; no daemon code reads the process cwd for `languages.toml`.

## 5. Scope

### In scope

- `crates/codegg-tui/src/lib.rs` prompt-transport test fixtures or a dedicated fixture helper.
- `crates/codegg-tui/src/app/modal.rs` `ensure_model_capabilities` and its model-load path.
- `crates/codegg-tui/tests/frontend_parity/tui_reconstruction.inc`.
- `src/lsp/mod.rs` `configured_service` and its tests.
- Focused tests and fixture checks.

### Explicitly out of scope

- Rewriting unrelated pre-existing TUI baseline failures or the whole test suite.
- Changing the `Session`/`ProjectTabState` contract or adding a new identity field.
- Changing the command catalog, frontend action set, or `models refresh` behavior.
- Reintroducing a project-root default for LSP discovery.

## 6. Required production changes

### Core/domain

- None.

### Storage and migrations

- None.

### Protocol and DTOs

- None.

### Runtime and concurrency

- **Prompt fixtures:** Give the two failing tests a bound active tab whose `project_id`, `workspace_id`, `session_id`, and `workspace_root` match the session and composer execution context. Prefer a dedicated fixture helper or a test-local binding over changing shared `make_test_app` if that would alter unrelated tests. For `socket_daemon_app_with_tab`, bind the existing tab's `session_id` and `workspace_id` to the session set by the test (or add the binding in the fixture). Keep a negative test that an unbound session still refuses on the ws-attach transport.
- **Bare `/models`:** Remove the `models refresh` command dispatch from the frontend-effect picker path. The picker may load model metadata through `TuiCommand::ModelDialogConnectionsLoad` and the existing per-connection model requests (for example the existing `ProviderConnectionModels` request) or through a dedicated non-command TUI task; it must not execute the catalog's `models` command from the bare form. Keep `refresh_models()` for the explicit `refresh` form and other callers that already own that effect. If the picker cannot load with existing read requests, stop and report the gap rather than changing the catalog kind.
- **Frontend parity fixture:** Update `tui_reconstruction.inc` to the current `SidebarWidget` fields. If `agent_runs`/`run_groups` moved to another owner (such as `App`), read them from that owner; if they no longer exist, remove the stale reconstruction entries rather than adding production fields. Verify the target compiles with `cargo check -p codegg-tui --test frontend_parity --locked`.
- **LSP wrapper:** Delete `configured_service` and migrate its callers to `configured_service_at_root(config, &root)` with a temporary or fixture root; no wrapper may call `std::env::current_dir()`. Keep the root-anchored catalog test.

### Frontend or operator surface

- No new dialog or toast. The prompt-transport tests now exercise the same bound-tab path production uses; the model picker still opens and its refresh form still refreshes.

### Security and authorization

- Keep `session_matches_target` strict and all daemon path validation unchanged. The LSP removal eliminates a process-cwd read; do not add a replacement.

### Documentation and static guards

- Update any docs that state the fixture behavior, the bare `/models` capability load, or the LSP service wrapper. Run `scripts/check_daemon_cwd_usage.py` (or the quick gate) to confirm no bare cwd usage remains. No new guard is required.

## 7. Ordered work packages

### Work package A — Prompt-transport fixtures and negative guard

Intent:

The two prompt-transport tests bind the tab to the session and workspace production requires.

Required changes:

- Update the fixtures/test setup and add a negative test for an unbound session.
- Run both previously failing tests plus the new negative test.

Acceptance evidence:

- Both tests pass; the unbound negative test still refuses or creates a session per the transport's existing contract; no assertion is weakened.

### Work package B — Bare `/models` frontend-effect contract

Intent:

The bare form opens the picker and records no daemon `models` command; the refresh form still records one.

Required changes:

- Change `ensure_model_capabilities` (or its picker load path) so the picker obtains connection/model data without dispatching the `models` command.
- Update `the_models_fold_gives_each_form_its_own_kind` only if the fixture needs the model-capability path to be exercised; keep the no-command assertion for the bare form and the `("models","refresh","")` assertion for the refresh form.
- Run the focused command-route test and any picker-load tests.

Acceptance evidence:

- The test passes with the bare form recording no `models` command; the refresh form still records `models refresh`; the catalog kind declarations are unchanged.

### Work package C — Frontend parity and LSP wrapper

Intent:

The parity test target compiles and the cwd-anchored LSP wrapper is gone.

Required changes:

- Update `tui_reconstruction.inc` fields.
- Delete `configured_service` and migrate its tests to `configured_service_at_root`.
- Run `cargo check -p codegg-tui --test frontend_parity --locked` and the LSP tests.

Acceptance evidence:

- The parity target compiles; the LSP tests pass with explicit roots; `check_daemon_cwd_usage.py` passes.

## 8. Failure, cancellation, restart, and contention semantics

- No runtime failure semantics change. A prompt fixture binding is synchronous test setup; a failed model-catalog load still logs its warning and leaves the picker usable. A deleted wrapper has no runtime caller, so no failure path exists.
- If the model dialog has no connection or model data, it keeps its existing loading/empty state; it must not fall back to issuing the `models` command.

## 9. Compatibility and migration

No wire, storage, or production API compatibility change. The test fixture changes make tests reflect production routing. The removed `configured_service` was test-only; no external caller exists in the tree. If a downstream caller is found, stop and report rather than restoring cwd defaulting.

## 10. Required tests

### Focused unit tests

- `async_cmd_tests::attach_mode_with_a_remote_channel_still_uses_the_remote_input_path`.
- `async_cmd_tests::socket_daemon_mode_never_takes_the_remote_input_path`.
- `command_route::command_route_tests::the_models_fold_gives_each_form_its_own_kind`.
- `src/lsp/mod.rs` configured-service tests using `configured_service_at_root`.

### Integration tests

- `cargo check -p codegg-tui --test frontend_parity --locked` succeeds.
- A model-picker test opens the dialog and confirms no `models` command is recorded; the refresh command still reaches the daemon.

### Restart and recovery tests

- None new; the fixture binding is deterministic. Existing socket session-create test remains green.

### Contention and cancellation tests

- Existing prompt-target race tests remain green; the new fixture does not bypass the stale-target guard.

### Security and negative tests

- An unbound session still refuses the ws-attach prompt and arms session creation on socket-daemon; the S006 gate is never relaxed.
- The LSP tests never rely on the process cwd; a tempdir root is passed explicitly.

### Migration and compatibility tests

- Existing `models` catalog and frontend-action tests pass; no catalog kind changed.
- Existing `SidebarWidget` render tests pass after the fixture update.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib async_cmd
cargo test -p codegg-tui --lib -- command_route
cargo check -p codegg-tui --test frontend_parity --locked
cargo test -p codegg --lib lsp
cargo test -p codegg --lib -- models
scripts/verify.sh quick
```

Use the actual test names/filters present at implementation time; do not claim a command that was not run.

## 12. Documentation updates

- Update any test or architecture note that describes the two baseline failures as pre-existing, and the frontend-parity compile gap as pre-existing, once they are repaired. Correction should be a dated factual note in the relevant closure record, not a rewrite of history.
- Update the `configured_service` removal in the LSP module docs if a wrapper is mentioned.

## 13. Acceptance criteria

- Both `async_cmd_tests` pass with coherent tab/session/workspace binding; an unbound negative test still refuses.
- Bare `/models` opens the picker and records no `models` daemon command; `/models refresh` still records `("models","refresh","")`.
- The `frontend_parity` target compiles; the `configured_service` wrapper is deleted and its tests use explicit roots.
- Focused tests and `scripts/verify.sh quick` pass; no contract, catalog, or authorization was weakened.

## 14. Stop conditions

- A prompt test cannot pass without relaxing `session_matches_target`; stop and report rather than changing the gate.
- The model picker cannot obtain its data without the `models` command and no read-only core request can supply it; stop and report the needed contract instead of changing the bare form's kind.
- The `frontend_parity` fixture needs a production field added back; stop and report the source mismatch.
- Another production caller of `configured_service` appears; stop and report instead of deleting an in-use function.

## 15. Closure evidence required

Record the fixture change, the negative test, the `/models` load path and test, the parity compile command and result, the deleted wrapper and migrated tests, exact focused results, and `scripts/verify.sh quick`.

## 16. Handoff notes

- `session_matches_target` is the S006 authority; do not add a test-only bypass. Bind `tab.session_id`, `tab.workspace_id`, `tab.project_id`, and `workspace_root` to the session/context.
- `App::refresh_models` is shared by the refresh form and other callers; do not delete it. Remove only the bare-picker invocation that reaches the `models` command.
- `configured_service` has only test callers at baseline; grep again at implementation time before deleting.

## Source verification

2026-12-22 — re-read `session_matches_target`, `make_test_app`, `socket_daemon_app_with_tab`, the two failing tests, `ensure_model_capabilities`, `refresh_models`, `command_catalog.rs` models forms, `tui_reconstruction.inc`, and `configured_service` at `bbd7fb55b`. No Cargo, build, test, or formatting command was run during planning.
