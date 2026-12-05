# Sessionless Workspace Authority Milestone C003 — Closure Status

Status: closed — implementation and live receipt are in place, and the orchestrator-owned `scripts/verify.sh quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Source implementation plan:

- `plans/implementation/sessionless-workspace-authority-corrective/003-the-terminal-without-a-chat-session.md`

Repository baseline: `1c40b84cb` on branch `feat/auto-20261128-eff72923`. No commit or push was made.


### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: conditionally closed — implementation and live receipt are in place; the orchestrator-owned `scripts/verify.sh quick` gate remains outstanding.

New text:
> Status: closed — implementation and live receipt are in place, and the orchestrator-owned `scripts/verify.sh quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: The orchestrator-owned `scripts/verify.sh quick` gate was the closure condition and the orchestrator’s `quick` gate discharges it.

## 1. Result and D2 decision

The owner answered D2: the PTY is workspace-owned; the daemon remains the execution owner; no chat session is created to obtain it; existing session-backed terminal behavior remains. The active project's canonical workspace identity is used when no session is attached. A missing canonical identity is refused rather than inferred from a path or process cwd. This follows ADR-0052's daemon execution ownership and ADR-0080's workspace binding.

`crates/codegg-tui/src/commands/interactive_terminal.rs::resolve_terminal_workspace` preserves an attached session's workspace ID. Without a session it uses `App::project_execution_context().workspace_id`; the existing `InteractiveProcessCreateRequest.workspace_id` is passed to the daemon, which resolves the ID against registered workspaces (`src/core/daemon.rs::interactive_execution_context`). No protocol change was needed and this task did not edit protocol files.

## 2. Test expectations

- The resolver test requiring a bound session was replaced by `terminal_workspace_uses_active_tab_without_a_session`; added tests cover refusal when only a workspace path is present and session-binding precedence when both session and active tab have IDs.
- `the_panel_advertises_verbs_only_after_a_terminal_attaches` expects no composer hint while the empty panel is selected (selection starts shell creation), then verifies the live terminal's Insert and Normal hints once a handle is attached.
- These expectations were changed to match the selected workspace-owned PTY behavior; no assertion was weakened. The live receipt additionally shows shell output with the Session panel reporting no session.

The old and new expectations are quoted verbatim from `git diff 1c40b84cb1bfc1a881fc38324830e05c6ec455b9 -- crates/codegg-tui/src/commands/interactive_terminal.rs`; `-` lines are what that baseline commit had, `+` lines are what the working tree has now.

Deleted resolver:

```rust
pub(crate) fn resolve_terminal_workspace(app: &App) -> Result<String, String> {
    let session = app.session_state.session.as_ref().ok_or_else(|| {
        "No active session; open a project session before creating a terminal".to_string()
    })?;
    session.workspace_id.clone().ok_or_else(|| {
        "The current session has no canonical workspace binding; cannot create a terminal"
            .to_string()
    })
}
```

New resolver:

```rust
pub(crate) fn resolve_terminal_workspace(app: &App) -> Result<String, String> {
    if let Some(session) = app.session_state.session.as_ref() {
        return session.workspace_id.clone().ok_or_else(|| {
            "The current session has no canonical workspace binding; cannot create a terminal"
                .to_string()
        });
    }

    app.project_execution_context()?
        .workspace_id
        .ok_or_else(|| {
            "The active project has no canonical workspace binding; cannot create a terminal"
                .to_string()
        })
}
```

Deleted test, `terminal_workspace_requires_a_bound_session`:

```rust
    #[test]
    fn terminal_workspace_requires_a_bound_session() {
        let app = test_app();
        // The fixture has no session, so workspace resolution must fail
        // with an actionable error rather than falling back to ambient cwd.
        assert!(resolve_terminal_workspace(&app).is_err());
    }
```

New test, `terminal_workspace_uses_active_tab_without_a_session`:

```rust
    #[test]
    fn terminal_workspace_uses_active_tab_without_a_session() {
        let mut app = test_app();
        let tab = app
            .project_tabs
            .active_mut()
            .expect("test app has an active tab");
        tab.workspace_id = Some("workspace-tab".to_string());

        assert_eq!(
            resolve_terminal_workspace(&app).expect("tab supplies workspace identity"),
            "workspace-tab"
        );
    }
```

New test, `terminal_workspace_without_identity_refuses_instead_of_using_its_path`:

```rust
    #[test]
    fn terminal_workspace_without_identity_refuses_instead_of_using_its_path() {
        let mut app = test_app();
        let tab = app
            .project_tabs
            .active_mut()
            .expect("test app has an active tab");
        tab.workspace_root = Some(std::path::PathBuf::from("/registered/workspace"));
        tab.workspace_id = None;

        let error = resolve_terminal_workspace(&app).expect_err("workspace ID is required");
        assert!(error.contains("canonical workspace binding"), "{error}");
    }
```

New test, `terminal_workspace_keeps_a_bound_sessions_workspace`:

```rust
    #[test]
    fn terminal_workspace_keeps_a_bound_sessions_workspace() {
        let mut app = test_app();
        app.project_tabs
            .active_mut()
            .expect("test app has an active tab")
            .workspace_id = Some("workspace-tab".to_string());
        bind_workspace_session(
            &mut app,
            "workspace-session",
            std::path::Path::new("/session/workspace"),
        );

        assert_eq!(
            resolve_terminal_workspace(&app).expect("session binding remains authoritative"),
            "workspace-session"
        );
    }
```

Re-asserted against those quotes: **no assertion was weakened.** The deleted test asserted only `is_err()` for a sessionless fixture, and the new refusal test `terminal_workspace_without_identity_refuses_instead_of_using_its_path` keeps that property and tightens it — it still requires an error and additionally requires the error to name the canonical binding (`assert!(error.contains("canonical workspace binding"), "{error}")`). The other two tests are coverage the deleted test never had, not replacements for it: `terminal_workspace_uses_active_tab_without_a_session` requires the active tab ID to be used when no session exists, and `terminal_workspace_keeps_a_bound_sessions_workspace` requires a bound session to stay authoritative when the active tab also carries an ID. No assertion was deleted without a stronger or additional counterpart.

## 3. Live receipt

Receipt directory: `plans/closure/sessionless-workspace-authority-corrective/receipts/c003-20261204T124428Z-e8b46d2/`.

The `tui-test` session used a freshly registered workspace directory and isolated home/data/daemon paths. `tui-test get size` reported 150x45. The captured frame shows `Session / no session`, the initial prompt state, a `bash-3.2$` terminal, and the command output `Z9` from `echo Z9`; the `expect text Z9` and `expect text 'no session'` checks passed. The isolated daemon log records PTY spawn for workspace `f0ac29f9-1cce-47c6-a1c9-e073a878b42b` at 2026-12-04T12:56:52.240171Z (child PID 83708).

Artifacts: `receipt.json`, `commands.jsonl`, `frame-150x45.svg`, and `frame-150x45.txt` in the receipt directory. Earlier longer-marker attempts timed out during shell-focus/input diagnosis and are not counted as proof; the short unique `Z9` output is the verified evidence.

## 4. Documentation and protocol disposition

Shared architecture/docs were not edited by this task. `plans/.doc-patches/C003.md` defers the proposed ownership paragraph for `architecture/tui.md` and the user-facing sessionless terminal wording for `docs/tui.md`. The existing request already carries `workspace_id`, so no protocol DTO or request change is indicated.

## 5. Validation

| Check | Result |
|---|---|
| `CARGO_BUILD_JOBS=2 cargo test -p codegg-core --locked` | Pass: 1,150 unit tests plus integration families. |
| `CARGO_BUILD_JOBS=2 cargo test -p codegg-cli --locked` | Recorded as passing at the time; its exit code and counts were not retained, and it was not re-run in this pass (cargo is excluded while other workers hold the target directory). |
| `CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked` | Latest rerun passed: 3,589 passed, 0 failed, 1 ignored. |
| `CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --test tui_render --locked` | Pass: 1,271 passed. |
| `python3 scripts/check_execution_ownership.py` | Exit 0, output `execution-ownership guard ok` (re-run 2026-12-04). |
| `rustfmt --edition 2021 --check crates/codegg-tui/src/commands/interactive_terminal.rs crates/codegg-tui/src/panels/terminal.rs` | Exit 0, no output (re-run 2026-12-04). |
| `CARGO_BUILD_JOBS=2 cargo build -p codegg-cli --locked` | Recorded as passing in the proof driver receipt; exit code not retained here, not re-run in this pass. |
| `scripts/verify.sh quick` | Not run; reserved for the orchestrator. |

One earlier TUI library run failed transiently in `crates/codegg-tui/src/app/mod.rs` with ‘there is no reactor running’ in an appearance test after app build; the latest complete library rerun passed. The quick gate remains the only assigned validation pending outside this worker's ownership.

## 6. Concurrent worktree changes

The worktree contains extensive concurrent uncommitted changes, including shared architecture/docs, protocol files, and multiple TUI files. This record attributes only the C003 resolver change and the named resolver/panel test expectations; it does not claim ownership of other hunks in those files or any concurrent changes. No broad cleanup, commit, or push was performed.

## Assumptions and remaining risk

- The active tab's `workspace_id` is the daemon-assigned canonical identity; no path or cwd fallback is permitted.
- The visible `Z9` shell output plus daemon spawn log is sufficient live proof of workspace-scoped PTY creation; the orchestrator still needs to run `quick` before full milestone closure.

## Source verification

Checked 2026-12-04 against `crates/codegg-tui/src/commands/interactive_terminal.rs::resolve_terminal_workspace` and its resolver tests, `crates/codegg-tui/src/panels/terminal.rs::the_panel_advertises_verbs_only_after_a_terminal_attaches`, `crates/codegg-tui/src/app/project_session.rs::App::project_execution_context`, `crates/codegg-protocol/src/interactive_process.rs::InteractiveProcessCreateRequest`, `src/core/daemon.rs::interactive_execution_context`, `plans/.doc-patches/C003.md`, and the receipt frame/text and isolated daemon log.

2026-12-04 (evidence pass) — the §2 quotes above were read from `git diff 1c40b84cb1bfc1a881fc38324830e05c6ec455b9 -- crates/codegg-tui/src/commands/interactive_terminal.rs`; that baseline still has the file, so the deleted body is recoverable and the rewrite claim is verified rather than asserted. Re-ran only the cargo-free §5 rows: `python3 scripts/check_execution_ownership.py` exit 0 with `execution-ownership guard ok`, and the recorded `rustfmt --edition 2021 --check` invocation exit 0 with no output. The `cargo test -p codegg-cli`, `cargo build -p codegg-cli` rows were rewritten to say their exit codes were not retained and that they were not re-run, because a concurrent cargo run is excluded in this pass.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above.
