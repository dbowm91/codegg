# Workorder Review Corrective Milestone 006 — Closure Status

Status: **closed** (2026-12-22)

Source implementation plan:

- `plans/implementation/workorder-review-corrective/006-test-baseline-and-cwd-wrapper.md`

Source subsystem roadmap:

- `plans/subsystems/workorder-review-corrective-addendum.md#12-milestone-status`

Repository baseline reviewed: `f0e063c8a` (HEAD; worktree carries the Workorder 9 Goal 2 changes).

Implementation commits or pull requests:

- Local Workorder 9 Goal 2 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

R006 is complete. Prompt test fixtures now bind coherent tab, session, workspace and project identity; an explicit negative test still refuses an unbound session. Bare `/models` no longer dispatches `models refresh`; the sessionless picker loads per-connection model rows through `ProviderConnectionList` and `ProviderConnectionModels`. The `frontend_parity` reconstruction fixture reads `agent_runs` and `run_groups` from the held projection snapshot and the target compiles. The test-only cwd-based `configured_service` wrapper is deleted; tests use `configured_service_at_root` with explicit temporary roots. Focused tests (async_cmd 90, command_route 46, picker 1, LSP 406, models 8), the frontend-parity compile check, and `scripts/verify.sh quick` (151 guards, 0 failed) pass.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Prompt fixtures bind matching tab/session/workspace/project identity; a genuinely unbound session still refuses | `prompt_test_session` and `bind_prompt_test_tab` in `crates/codegg-tui/src/lib.rs`; `attach_mode_with_a_remote_channel_still_uses_the_remote_input_path`, `socket_daemon_mode_never_takes_the_remote_input_path`, `attach_mode_refuses_a_session_not_bound_to_the_active_tab` | pass | The S006 gate `session_matches_target` is unchanged; only fixtures bind coherent identity, and the negative case still refuses |
| Bare `/models` opens the picker without recording a `models` command; `/models refresh` keeps its daemon form | `start_model_dialog_connections`, `ensure_model_capabilities` and `sessionless_picker_reads_models_without_a_models_command`; `crates/codegg-core/src/command_catalog.rs` bare/refresh kinds | pass | The picker reads `ProviderConnectionList` and per-connection `ProviderConnectionModels`; the refresh form still records `models refresh` |
| `frontend_parity` compiles and mirrors current `SidebarWidget` fields | `crates/codegg-tui/tests/frontend_parity/tui_reconstruction.inc`; `cargo check -p codegg-tui --test frontend_parity --locked` | pass | Reads `agent_runs`/`run_groups` from the held projection snapshot; no production field added |
| The cwd-based `configured_service` wrapper is deleted; tests use explicit roots and no daemon code reads cwd for `languages.toml` | `src/lsp/mod.rs` `configured_service_at_root`; `scripts/check_daemon_cwd_usage.py`; `scripts/check_lsp_service_identity.py` | pass | Wrapper had only test callers; daemon identity remains root-anchored |
| Focused tests and quick pass; no baseline or contract weakened | §4 | pass | 90 / 46 / 1 / 406 / 8; quick 151 guards, 0 failed |

## 3. Production implementation evidence

- `crates/codegg-tui/src/lib.rs`: adds `prompt_test_session` and `bind_prompt_test_tab`; the fixture apps used by `attach_mode_with_a_remote_channel_still_uses_the_remote_input_path` and `socket_daemon_mode_never_takes_the_remote_input_path` bind the matching session/workspace/project identity instead of only seeding `session_state.session`. `attach_mode_refuses_a_session_not_bound_to_the_active_tab` leaves the tab unbound and asserts the remote channel receives nothing.
- `crates/codegg-tui/src/commands/session_selection.rs`, `crates/codegg-tui/src/app/modal.rs` and `crates/codegg-tui/src/app/mod.rs`: the sessionless picker loads per-connection model rows with the existing read-only `ProviderConnectionList` and `ProviderConnectionModels` core requests; the bare picker no longer enqueues `models refresh`. The explicit refresh form still sends its daemon command.
- `crates/codegg-tui/tests/frontend_parity/tui_reconstruction.inc`: reads `agent_runs` and `run_groups` from the held projection snapshot; no obsolete `SidebarWidget` fields are read.
- `src/lsp/mod.rs`: deletes the test-only cwd-based `configured_service` wrapper; tests call `configured_service_at_root` with explicit temporary roots.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-tui --lib async_cmd
cargo test -p codegg-tui --lib -- command_route
cargo test -p codegg-tui --lib -- sessionless_picker_reads_models_without_a_models_command
cargo check -p codegg-tui --test frontend_parity --locked
cargo test -p codegg --lib lsp
cargo test -p codegg --lib -- models
python3 scripts/check_daemon_cwd_usage.py
python3 scripts/check_lsp_service_identity.py
scripts/verify.sh quick
```

### Results

- `async_cmd`: 90 passed, including `attach_mode_with_a_remote_channel_still_uses_the_remote_input_path` and `socket_daemon_mode_never_takes_the_remote_input_path`.
- `command_route`: 46 passed; the models fold test confirms the bare and refresh forms keep their own kinds.
- `sessionless_picker_reads_models_without_a_models_command`: 1 passed.
- `cargo check -p codegg-tui --test frontend_parity --locked`: pass.
- `lsp`: 406 passed.
- `models`: 8 passed.
- `check_daemon_cwd_usage.py`: pass.
- `check_lsp_service_identity.py`: pass (2 daemon sites, 2 local-by-design sites, 144 test construction sites).
- `scripts/verify.sh quick`: 151 guards passed, 0 failed.

## 5. Invariant review

- `session_matches_target` remains the S006 authority; a genuinely unbound session still refuses a prompt. Fixtures now carry coherent identity rather than bypassing the gate.
- A socket-daemon new repo still creates a session when no session exists; `socket_daemon_new_repo_creates_a_session_instead_of_deadlocking` remains green.
- The `models` catalog keeps the bare form `FrontendEffect` and the refresh form `DaemonEffect`; the frontend-action guard remains closed.
- `SidebarWidget` production fields are unchanged; the parity fixture follows current fields.
- `configured_service_at_root` remains the production entry point; no daemon code reads the process cwd for `languages.toml`.

## 6. Failure and recovery review

- An unbound session in attach mode is refused and does not reach the remote input channel; `attach_mode_refuses_a_session_not_bound_to_the_active_tab` asserts no send and no pending send.
- The bare picker load path issues only `ProviderConnectionList` and per-connection `ProviderConnectionModels` requests; it has no `models` command fallback.
- The explicit `models refresh` form still reaches the daemon command path.
- The deleted LSP wrapper was test-only; no production failure path depended on it. Tests use explicit temporary roots and do not rely on the process cwd.

## 7. Migration and compatibility review

No wire, storage, protocol DTO, production `Session`/`ProjectTabState` contract or command catalog change. Test fixtures and the parity reconstruction only. The removed `configured_service` was test-only; no external caller existed. The `models` catalog keeps its existing forms.

## 8. Security review

No authority or execution boundary changed. `session_matches_target` is not relaxed; the negative test pins refusal. LSP service construction requires an explicit root instead of the daemon process cwd, preserving workspace authority. No secrets or logging changes.

## 9. Documentation and operations

Updated `architecture/lsp.md` to replace `configured_service` references with `configured_service_at_root`, record the guard counts (2 daemon, 2 local-by-design, 144 test construction sites) and add a dated source verification line. This closure record carries the dated correction for the repaired baseline tests, the `frontend_parity` compile gap and the removed wrapper; earlier records are not rewritten.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | The `frontend_parity` target was compile-checked, not executed as an integration test in R006. | The compile gap is closed; the family runtime assertions remain covered by the existing suite when run. | None required by R006; the plan required the compile check. |
| low | No live `tui-test` receipt was captured for the bare `/models` picker. | The regression records the read-only core requests but does not drive a real terminal picker. | None required by R006; add a live picker receipt if later driving the TUI. |

## 11. Roadmap disposition

Milestone R006 closed. R001–R005 and R007 are independent and closed in the same local Workorder 9 Goal 2 pass.

## 12. Registry updates

Updated the roadmap status table and `plans/registry.md` row to closed with this record; Workorder 9 progress recorded locally. No push was performed.

## Source verification

**2026-12-22** — re-read `prompt_test_session`, `bind_prompt_test_tab`, `attach_mode_refuses_a_session_not_bound_to_the_active_tab`, `sessionless_picker_reads_models_without_a_models_command`, `tui_reconstruction.inc`, `configured_service_at_root` and the two LSP guards; ran the commands above and `scripts/verify.sh quick` on the worktree at baseline `f0e063c8a` with the Goal 2 changes uncommitted.
