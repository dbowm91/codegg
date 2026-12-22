# Workorder Review Corrective Roadmap

Status: closed 2026-12-22 — R001–R007 closed locally; Workorder 9 Goal 2 complete

Long-term references:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/001-terminology-and-domain-model.md#16-frontend-input-terms`
- `plans/002-long-term-roadmap.md#cross-phase-execution-rules`

Related ADRs:

- None proposed. Every correction restores behavior already required by the reviewed workorders and existing contracts. Stop for an ADR if implementation evidence requires changing the session-event protocol shape, config discovery precedence, ACP session authority, or desktop ownership.

## 1. Purpose and ownership boundary

This workstream corrects defects found by the Workorder 9 Goal 1 review of Workorders 1–8 at baseline `bbd7fb55b`. It owns the code and review-record changes in the seven milestones below. It consumes the existing session-event transport, Git diff helpers, TUI file-tree state, ACP server loop, debug manager, keymap resolver, global config selection, and existing test fixtures. It does not own the 41 legacy `bugs.md` findings, new code-quality or comment-policy work, or any push/merge activity.

## 2. Work classification

### Invariants

- A session event subscription is scoped to one connection and one session; re-subscribing neither duplicates filters nor replays events the client already applied.
- A file-tree paste source names a current workspace-relative path or is absent; a deleted or renamed source is never reused.
- A configured editor binding remains reachable in VIM Normal mode before VIM motions claim the key.
- An ACP session is usable only from the connection that created, loaded, or resumed it, and every binding owns at most one live subscription.
- A failed debug breakpoint apply leaves the published breakpoint state equal to the pre-request state.
- A fresh profile never selects a global config path whose writer refuses the intended delta.
- A test fixture binds the same tab, session, and workspace identity that production activation binds.

### Capabilities

- Reopening a session resumes event delivery from the last seen sequence without growing the daemon filter list.
- A deletion-only diff hunk marks the file changed without claiming a phantom line range.
- VIM mode honors configured editor bindings and falls back to VIM motions.
- Debug launcher copy is truthful and does not use the prohibited absence phrase.
- A fresh profile persists configured `vim_mode` and `panel_layout`.

### Infrastructure

- A connection-side subscription record keyed by session id and last applied event sequence, paired with filter replacement in the daemon socket subscription handler.
- Breakpoint cache snapshot and restore across a failing adapter apply.
- A new-file global config default that matches a writable format.
- Regression tests and corrected review records for every milestone.

### Polish

- Remove the dangling `App::situational_facts` comment in `crates/codegg-tui/src/app/turn_submit.rs`.
- Correct the closure counts, claims, and workorder record mismatches named in R007.

## 3. Non-goals

- The 32 open legacy `bugs.md` findings and the new findings recorded by the bug-hunt audit. Goal 4 owns those through its own corrective plan.
- A desktop `editor.toml` bridge. Workorder 6 states that desktop is not a current priority; R007 corrects the record to TUI-only delivery and records the desktop consumer as deferred.
- Any push, CI, or merge activity. The standing local-only rule applies to Workorder 9.
- New features, protocol variants, config keys, or a change to the session-event replay semantics for caught-up clients.
- Discharging live external evidence: Eggpass OAuth sign-in, a real debug adapter, live ACP `load`/`resume`/`close`/`cancel`/`authenticate`, or a literal `Ctrl+m` binding. Those remain recorded limitations unless the required environment is supplied.

## 4. Current state

At baseline `bbd7fb55b` the Workorder 9 Goal 1 audits established:

- **Workorders 1 and 2 — partial.** `crates/codegg-tui/src/components/dialogs/debug.rs` renders the heading `No active session` in `DebugDialog::launcher_lines`, and three tests pin that literal. `crates/codegg-tui/src/app/mod.rs` `App::ensure_session_event_stream` calls `subscribe_session_events(session_id, None)` on every call; `src/core/transport/daemon_socket.rs` `CoreFrame::Subscribe` appends another `EventFilter` and replays `from_event_seq.unwrap_or(0)`, so a repeat subscription duplicates filters and replays the whole session history. The recorded live OAuth, live `continue`, and literal `ctrl+m` limitations remain truthful.
- **Workorders 3 and 4 — partial.** The same session replay defect spans both. `crates/egggit/src/diff.rs` `parse_changed_lines` emits a line range at `hunk_new_start.max(1)` for a pure-deletion hunk, and two tests pin that phantom anchor. `crates/codegg-tui/src/app/state/file_tree.rs` `mark_paste_source` stores a relative path that is never invalidated or remapped when a mutation completes in `crates/codegg-tui/src/commands/file_tree.rs` `apply_workspace_file_mutation`. `crates/codegg-tui/src/app/turn_submit.rs` carries a dangling comment referring to `App::situational_facts`. Workorder 3's literal target path was never touched and Workorder 4 Goal 5 push was not performed; both are record mismatches rather than code defects.
- **Workorder 5 — pass.** Receipts and provenance verified; no concrete code defect found.
- **Workorder 6 — fail on strict acceptance.** `crates/codegg-tui/src/commands/editor.rs` `editor_buffer_key` sends `vim_mode` straight to `vim_buffer_key`, bypassing the configured lookup in `handle_normal_key`. `crates/codegg-config/src/paths.rs` `global_config_path` falls back to `codegg.yaml`, while `crates/codegg-config/src/config_write.rs` `splice_yaml_delta` accepts only one `connections.<id>` entry, so `vim_mode` and `panel_layout` cannot persist on a fresh profile. The desktop `editor.toml` consumer claim is unfulfilled, `plans/closure/repos-panel/001-status.md` misstates archived fork-title reuse, and the K003 closure/audit matrix miscounts stock Helix captures.
- **Workorder 7 — pass.** GP001–GP004 receipts and provenance verified; the Git panel tests pass; no concrete defect found.
- **Workorder 8 — partial.** `src/acp.rs` `session/prompt` submits for a session id without checking that the connection owns it, unlike `session/set_mode`. The `session/load`/`session/resume` arm skips `MAX_ACP_SESSIONS` and overwrites an existing `SessionBinding` without unsubscribing it. `dev/harness_lab/improve.py` `CANDIDATE_GATE_SEQUENCE` and `dev/harness_lab/tests/test_improve.py` name a test target and fixture path that do not exist. `src/debug/manager.rs` `set_breakpoints` pre-inserts unverified breakpoints and returns on adapter error without restoring the previous cache entry. The debug launcher heading above is also a Workorder 8 regression.
- **Baseline test and contract defects.** `crates/codegg-tui/src/lib.rs` fixtures `make_test_app` and `socket_daemon_app_with_tab` leave the project tab's `session_id` and `workspace_id` unbound, so two `async_cmd_tests` fail deterministically. Bare `/models` opens the picker and its `ensure_model_capabilities` still issues a `models refresh` command, contradicting the form's frontend-effect contract. `crates/codegg-tui/tests/frontend_parity/tui_reconstruction.inc` still reads removed `SidebarWidget` fields and does not compile. `src/lsp/mod.rs` `configured_service` anchors `languages.toml` discovery at the process cwd and has only test callers.

## 5. Target architecture

Session event delivery keeps one filter per `(connection, session_id)` in the daemon socket connection state. A repeat `Subscribe` replaces or updates that filter rather than appending, and its replay cursor is the last `event_seq` the TUI applied for that session on that connection; a new connection starts from zero. The TUI records the sequence from each accepted `EventEnvelope` in the same place it owns the session event stream and clears it when the connection generation changes.

Diff changed-line projection continues to list every non-deleted changed file. A hunk with only removals contributes no `LineRange`; a file whose only changes are deletions remains in `ChangedLinesSummary::files` with an empty range list so the file-level change marker is retained. The file-tree paste source is presentation state validated at completion: a delete clears a matching source, and a rename remaps a matching source to the destination or clears it.

The ACP session map remains connection-local. `session/prompt` refuses an unbound id with `-32602` before any turn is submitted. `session/load` and `session/resume` enforce the same `MAX_ACP_SESSIONS` cap as `session/new`, and rebinding an id unsubscribes the previous subscription before inserting the new binding.

Debug `set_breakpoints` publishes the cache only after the adapter apply succeeds for every selected session; any error restores the pre-request entry and removes a newly created key. The debug launcher retains its breakpoint and session sections with a heading that does not claim there is no active session.

In VIM Normal mode, configured `EditorKeymap` editor bindings resolve first, including a pending prefix; unmatched keys fall back to the existing VIM burst. The global config fallback selects `codegg.jsonc` (the first existing-candidate name) when no candidate exists, while existing file precedence is unchanged.

The TUI test fixtures bind `tab.session_id`, `tab.workspace_id`, and `tab.project_id` to the same identity as the active session and execution context. Bare `/models` keeps its frontend-effect contract and does not dispatch a daemon `models` command from the picker's capability path. The `frontend_parity` reconstruction fixture mirrors current `SidebarWidget` fields. The cwd-anchored `configured_service` wrapper is removed and its tests use `configured_service_at_root`.

## 6. Dependency graph

```text
R001 session-event continuity
R002 diff anchors and paste source
R003 ACP connection binding and harness gate
R004 debug publication and launcher copy
R005 keymap and config persistence
R006 test baseline and cwd wrapper
R007 review-record truthfulness
```

There are no hard dependencies among R001–R006; each owns disjoint files. R005 touches TUI editor and config sources while R001 touches the TUI event stream; R002 touches the TUI file tree; R003 touches ACP and harness-lab Python; R004 touches the debug manager and debug dialog; R006 touches TUI test fixtures, command-route tests, and the LSP wrapper. R007 is an operational last step so the corrected records describe the landed code, but its closure-record edits are independent of R001–R006 and may land earlier if a record-only correction is ready.

## 7. Milestones

### Milestone R001 — Session event-stream resubscription continuity

Class: capability (with invariant).

Objective: make repeat session subscription idempotent and resume from the last applied event sequence instead of replaying history from zero.

Dependencies: none hard; consumes the existing `CoreFrame::Subscribe` `from_event_seq` field and `EventEnvelope::event_seq`.

Deliverable boundary: implementation plan 001; `App::ensure_session_event_stream` and its subscription-state owner in `crates/codegg-tui/src/app`, the `CoreFrame::Subscribe` handler in `src/core/transport/daemon_socket.rs`, and focused TUI/daemon transport tests. No protocol field or replay-semantics change for a new connection.

User or operator value: resubmitting or switching to a session delivers only missed events once and does not multiply per-connection filters or re-open stale question/permission dialogs from replayed history.

Exit conditions: repeat subscribe for one session on one connection leaves one filter; the daemon replays only events strictly after the supplied cursor; the TUI supplies its last applied sequence and resets it on a new connection; focused regression tests pass.

Deferred work: a protocol-level multi-session filter list and global subscription redesign.

### Milestone R002 — Diff anchors and file-tree paste source truthfulness

Class: capability correctness.

Objective: stop emitting a line anchor for deletion-only hunks and keep the paste source valid across rename and delete.

Dependencies: none hard.

Deliverable boundary: implementation plan 002; `crates/egggit/src/diff.rs` `parse_changed_lines`/`Section::finish_hunk` and its tests; `crates/codegg-tui/src/app/state/file_tree.rs` paste-source state and `crates/codegg-tui/src/commands/file_tree.rs` mutation completion and tests.

User or operator value: the diff view highlights only real changed lines and the files panel never pastes from a path that no longer exists.

Exit conditions: a deletion-only hunk yields no `LineRange`, the file remains in `ChangedLinesSummary::files` with zero ranges, the existing changed-line tests are updated to the truthful expectation, a delete clears the matching paste source, a rename remaps or clears it, and focused tests pass.

Deferred work: history-view deletion anchors and any redesign of the Git change DTO.

### Milestone R003 — ACP connection-bound sessions and harness gate

Class: capability correctness and security boundary.

Objective: enforce connection ownership and session limits for ACP sessions and point the harness candidate gate at the real ACP test target and fixture.

Dependencies: none hard.

Deliverable boundary: implementation plan 003; `src/acp.rs` `session/prompt`, `session/load`, `session/resume`, and `session/close` binding helpers; `dev/harness_lab/improve.py` `CANDIDATE_GATE_SEQUENCE`; `dev/harness_lab/tests/test_improve.py`; focused ACP and harness-lab tests.

User or operator value: one ACP connection cannot drive or leak another connection's session, the published session cap holds on every session-creating method, and the harness gate runs an existing ACP test.

Exit conditions: `session/prompt` for an unbound id returns `-32602` and submits no turn; `session/load`/`resume` refuse at the cap and unsubscribe a previous binding before rebinding; close still unsubscribes; the harness gate names `cargo test -p codegg-cli --test cli_protocols -- acp` and the existing `acp_stdio.inc` fixture; focused tests pass.

Deferred work: live ACP `load`/`resume`/`close`/`cancel`/`authenticate` evidence, which requires a real external harness.

### Milestone R004 — Debug publication and launcher truthfulness

Class: capability correctness.

Objective: publish breakpoints only after adapter apply and remove the prohibited absence wording from the debug launcher.

Dependencies: none hard.

Deliverable boundary: implementation plan 004; `src/debug/manager.rs` `set_breakpoints`; `crates/codegg-tui/src/components/dialogs/debug.rs` `launcher_lines` and its tests; `src/core/tests/fake_dap_adapter.py` and focused debug/TUI render tests.

User or operator value: a rejected breakpoint set never leaves phantom unverified breakpoints or a stale cache behind, and the debug launcher reads truthfully when no debug session is open.

Exit conditions: a fake adapter that rejects `setBreakpoints` leaves `BreakpointsGet` at the pre-request state for one- and two-session cases; a failed clear keeps the prior cache; the launcher heading and body do not contain the prohibited literal and the pinned tests assert the new copy; focused tests pass.

Deferred work: real adapter interop evidence, which remains recorded as a limitation.

### Milestone R005 — Keymap and fresh-profile config persistence

Class: capability correctness.

Objective: honor configured editor bindings in VIM Normal mode and make the fresh-profile global config path writable for `vim_mode` and `panel_layout`.

Dependencies: none hard.

Deliverable boundary: implementation plan 005; `crates/codegg-tui/src/commands/editor.rs` `editor_buffer_key` and the VIM key handler; `crates/codegg-config/src/paths.rs` `global_config_path` and its tests; relevant docs and the TUI editor keymap tests.

User or operator value: a user who configures an editor binding gets it in both keymap profiles, and a first-run profile can persist the settings the TUI exposes.

Exit conditions: VIM Normal mode resolves a configured binding before VIM motions, including a multi-key prefix, and falls back to VIM motion for an unconfigured key; a fresh profile selects `codegg.jsonc`, existing candidate precedence is unchanged, and `vim_mode`/`panel_layout` deltas persist; focused tests pass.

Deferred work: a desktop `editor.toml` consumer and a broader YAML splice feature.

### Milestone R006 — Test baseline and process-cwd wrapper corrections

Class: infrastructure and polish.

Objective: restore the deterministic test baseline and remove the cwd-anchored LSP wrapper.

Dependencies: none hard.

Deliverable boundary: implementation plan 006; `crates/codegg-tui/src/lib.rs` `make_test_app` and `socket_daemon_app_with_tab`; `crates/codegg-tui/src/app/modal.rs` `ensure_model_capabilities` and the bare `/models` contract test; `crates/codegg-tui/tests/frontend_parity/tui_reconstruction.inc`; `src/lsp/mod.rs` `configured_service` and its tests.

User or operator value: the TUI library baseline no longer masks real failures, the `frontend_parity` target compiles, bare `/models` honors its catalogued kind, and daemon-adjacent code cannot accidentally read the process cwd for language discovery.

Exit conditions: the two prompt-transport tests bind the tab coherently and pass, plus a negative unbound test still refuses; the bare `/models` path issues no daemon `models` command and the refresh form still does; `cargo check -p codegg-tui --test frontend_parity --locked` passes; `configured_service` is deleted and its two tests use `configured_service_at_root`; focused tests pass.

Deferred work: unrelated pre-existing baseline failures outside these targets.

### Milestone R007 — Review-record and comment truthfulness

Class: polish.

Objective: correct the Workorder 6 closure claims, the Workorder 3/4 record mismatches, and the dangling `App::situational_facts` comment.

Dependencies: none hard; operational last step after R001–R006 so records describe landed code.

Deliverable boundary: implementation plan 007; `plans/closure/repos-panel/001-status.md`, `plans/closure/tui-keymap-and-vim-parity/003-status.md` or its audit matrix, the Workorder 6 closure record for the desktop `editor.toml` consumer claim, `crates/codegg-tui/src/app/turn_submit.rs`, and the external Workorder 3/4 records.

User or operator value: the planning record no longer claims a desktop consumer or a stock-capture count that is not true, and an agent cannot follow a dangling comment to a deleted method.

Exit conditions: the repos-panel closure states archived titles remain reserved and soft-deleted titles are freed; the K003 record states nine stock Helix captures; the Workorder 6 closure states the TUI-only delivery and desktop deferred; the Workorder 3/4 record facts are recorded without rewriting prior progress; the dangling comment is removed; docs and guards pass.

Deferred work: none beyond the recorded live-evidence limitations.

## 8. Cross-cutting requirements

### Storage and migration

No schema or persisted-data migration is required. The config-path correction changes only the default path chosen for a new profile; existing files keep their current precedence.

### Protocol and compatibility

No new frame or DTO field is introduced. R001 uses the existing `CoreFrame::Subscribe::from_event_seq` cursor. R002 changes only the derived changed-line projection for deletion-only hunks; the file list and DTO shape stay unchanged. R003 uses the existing ACP error code `-32602` and existing session cap.

### Security and authorization

ACP session binding stays connection-local and fails closed. Debug breakpoint ownership checks stay in place before any cache mutation. The LSP wrapper removal narrows a cwd-reading path; no authority is added.

### Concurrency, cancellation, and recovery

R001 must reset its cursor on a new connection generation and not let a stale subscription completion overwrite a newer session's state. R004 must serialize or guard the breakpoint cache restore so a failed request cannot overwrite a later successful request's published state. R002's mutation completion remains generation-fenced to the tree root and request identity.

### Observability and audit

Keep existing tracing warnings on subscription or breakpoint failure. Do not add logging that includes secrets. No new toast or user-visible error class is added.

### Performance and resource use

R001 removes unbounded per-connection filter growth and excess replay. R004 holds the cache lock for bounded map updates only. R005 does no extra I/O beyond the existing config candidate check.

### Documentation and operations

Update `docs/configuration.md` only where the global config default or VIM binding behavior is stated. Update the matching architecture doc and skill together only if a contract changes. Closure records in R007 are corrected as dated factual notes, never by rewriting historical progress.

## 9. Verification strategy

- R001: focused TUI `ensure_session_event_stream` tests plus daemon-socket `Subscribe` tests in `cargo test -p codegg --lib -- daemon_socket` (or the nearest module filter) and a repeat-subscribe/replay-cursor regression.
- R002: `cargo test -p egggit --lib -- diff`, `cargo test -p codegg-tui --lib -- file_tree`, plus the changed-line integration test in `crates/egggit` and a paste-source delete/rename regression.
- R003: `cargo test -p codegg --lib acp`, `cargo test -p codegg-cli --test cli_protocols acp`, and the harness-lab unittest for `test_improve`.
- R004: `cargo test -p codegg --lib debug`, `cargo test -p codegg-tui --test tui_render -- debug`, and the fake-adapter breakpoint rollback regression.
- R005: `cargo test -p codegg-tui --lib -- commands::editor::tests`, `cargo test -p codegg-tui --lib -- editor_keymap`, `cargo test -p codegg-config --lib`, plus the VIM configured-binding and fresh-profile persistence regressions.
- R006: `cargo test -p codegg-tui --lib async_cmd`, `cargo test -p codegg-tui --lib -- command_route`, `cargo check -p codegg-tui --test frontend_parity --locked`, `cargo test -p codegg --lib lsp`.
- R007: `python3 scripts/check_doc_budget.py` if touched docs are in range, `python3 scripts/check_comment_budget.py` and `scripts/verify.sh quick`; inspect the corrected record paths and the removed comment.

Each milestone also runs `scripts/verify.sh quick` after its focused tests, and the final closure records the exact commands and results actually run.

## 10. Risks and decision points

- **Subscription cursor ownership.** The TUI must associate the cursor with the connection generation and session; a cursor from an earlier connection must not be sent to a new one. Implementation must inspect how the connection generation is represented before choosing the field.
- **Concurrent breakpoint sets.** Restoring a snapshot after a failed apply must not clobber a newer request's published state. If per-key serialization is the only safe option, hold the existing lock across the apply or use a monotonic request token; record the choice.
- **Deletion-only diff behavior.** Removing the range must keep the file in `summary.files`. Existing tests that assert the old anchor are corrected, not deleted; the diff view still marks deleted files changed.
- **Bare `/models` contract.** The picker calls `ensure_model_capabilities`, which currently issues a `models refresh` when the catalog is incomplete. If the capability catalog has another existing source, remove the eager refresh; otherwise declare the read-only refresh in the catalog/docs and update the test. The chosen contract must keep the frontend-action guard truthful.
- **Config fallback.** Changing only the new-file global default must preserve `codegg.jsonc` > `codegg.json` > `codegg.yaml` > `codegg.yml` > `config.json` precedence for existing files.
- **Record corrections.** Workorder 3/4 progress documents are append-only provenance; correct them with a dated note rather than rewriting earlier entries. Workorder 9 Goals 5–6 push/merge steps conflict with the standing no-push rule and are recorded as local-only.

## 11. Completion definition

R001–R007 are implemented with their focused regression evidence, `scripts/verify.sh quick` passes at the closing commit, and every milestone's closure record states the actual commands run and the residual limitations. No legacy `bugs.md` finding is silently pulled into this workstream; Goal 4 owns those.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| R001 | closed 2026-12-22 | `plans/implementation/workorder-review-corrective/001-session-event-stream-continuity.md` | `plans/closure/workorder-review-corrective/001-status.md` | none |
| R002 | closed 2026-12-22 | `plans/implementation/workorder-review-corrective/002-diff-anchors-and-paste-source.md` | `plans/closure/workorder-review-corrective/002-status.md` | none |
| R003 | closed 2026-12-22 | `plans/implementation/workorder-review-corrective/003-acp-binding-and-harness-gate.md` | `plans/closure/workorder-review-corrective/003-status.md` | none |
| R004 | closed 2026-12-22 | `plans/implementation/workorder-review-corrective/004-debug-publication-and-launcher-copy.md` | `plans/closure/workorder-review-corrective/004-status.md` | none |
| R005 | closed 2026-12-22 | `plans/implementation/workorder-review-corrective/005-keymap-and-config-persistence.md` | `plans/closure/workorder-review-corrective/005-status.md` | none |
| R006 | closed 2026-12-22 | `plans/implementation/workorder-review-corrective/006-test-baseline-and-cwd-wrapper.md` | `plans/closure/workorder-review-corrective/006-status.md` | none |
| R007 | closed 2026-12-22 | `plans/implementation/workorder-review-corrective/007-review-record-and-comment-truthfulness.md` | `plans/closure/workorder-review-corrective/007-status.md` | none |

All seven milestones closed locally on 2026-12-22 at the Workorder 9 Goal 2 commit; no push was performed. Workorder 9 Goals 5–6 push/merge steps conflict with the standing no-push rule and are recorded as local-only.

## Source verification

2026-12-22 — re-read the Workorder 9 Goal 1 audit results and the current code sites for `App::ensure_session_event_stream`, `CoreFrame::Subscribe`, `parse_changed_lines`, `mark_paste_source`, `apply_workspace_file_mutation`, `editor_buffer_key`, `global_config_path`, `splice_yaml_delta`, `src/acp.rs` session arms, `set_breakpoints`, `DebugDialog::launcher_lines`, `CANDIDATE_GATE_SEQUENCE`, `configured_service`, `make_test_app`, `tui_reconstruction.inc`, `ensure_model_capabilities`, and `command_catalog.rs` models forms at `bbd7fb55b`. No Cargo, build, test, or formatting command was run in this planning session.

2026-12-22 (closure) — re-read the seven closure records `plans/closure/workorder-review-corrective/001-status.md`–`007-status.md` and the Workorder 9 Goal 2 verification results recorded there; updated the roadmap status and §12 table. No push was performed.
