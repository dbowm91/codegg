# TUI Absence and Box Behaviour Milestone B002 — Closure Status

Status: **closed** — every receipt §15 names exists, captured from a binary built out of this worktree; the two previously red render assertions pass on current source; and §15’s “rewritten tests with old and new expectations quoted in the commit message” is discharged by the landing commit 7f116a0, whose message quotes every changed expectation line in the milestone’s nine files, old and new, under the heading “B002 section 15: the rewritten test expectations, old and new”. The orchestrator’s `scripts/verify.sh quick` gate (§13 criterion 7) is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Source implementation plan:

- plans/implementation/tui-absence-and-box-behaviour-corrective/002-one-close-key-and-one-filter-key.md

Repository state: uncommitted worktree on feat-auto-20261128-eff72923, baseline 1c40b84cb. No commit or push was made. Shared architecture/tui.md and docs/tui.md were not modified; the proposed wording is in plans/.doc-patches/B002.md.


### Status correction 2026-12-05 — the quick gate is discharged, §15’s commit-message condition is not

Old text:
> Status: **conditionally closed** — every receipt §15 names now exists, captured from a binary built out of this worktree, and the two previously red render assertions pass on current source. Two conditions stay open and both belong to another owner: §15's "rewritten tests with old and new expectations quoted in the commit message" cannot be produced by a task forbidden to commit, and `scripts/verify.sh quick` (§13 criterion 7) is the orchestrator's gate and was not run here.

New text:
> Status: **conditionally closed** — every receipt §15 names now exists, captured from a binary built out of this worktree, and the two previously red render assertions pass on current source. One condition stays open and it belongs to another owner: §15’s "rewritten tests with old and new expectations quoted in the commit message" cannot be produced by a task forbidden to commit. The orchestrator’s `scripts/verify.sh quick` gate (§13 criterion 7) is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: §13 criterion 7’s `quick` gate was the orchestrator’s check and it is discharged by that run’s `quick` tier. §15’s requirement that the rewritten tests quote the old and new expectations in the commit message still belongs to a task that is forbidden to commit, so the milestone stays conditionally closed.

### Status correction 2026-12-05 — §15’s commit-message condition is discharged by the landing commit

Old text:
> Status: **conditionally closed** — every receipt §15 names now exists, captured from a binary built out of this worktree, and the two previously red render assertions pass on current source. One condition stays open and it belongs to another owner: §15’s "rewritten tests with old and new expectations quoted in the commit message" cannot be produced by a task forbidden to commit. The orchestrator’s `scripts/verify.sh quick` gate (§13 criterion 7) is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

New text:
> Status: **closed** — every receipt §15 names exists, captured from a binary built out of this worktree; the two previously red render assertions pass on current source; and §15’s “rewritten tests with old and new expectations quoted in the commit message” is discharged by the landing commit 7f116a0, whose message quotes every changed expectation line in the milestone’s nine files, old and new, under the heading “B002 section 15: the rewritten test expectations, old and new”. The orchestrator’s `scripts/verify.sh quick` gate (§13 criterion 7) is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: The landing commit exists and its message carries the §15 evidence: every changed expectation line in the milestone’s nine files is quoted old and new. The condition was never a defect; it was work for an owner permitted to commit.

### Status correction 2026-12-05 — the landing commit satisfies §15

Old text:
> Status: **conditionally closed** — every receipt §15 names now exists, captured from a binary built out of this worktree, and the two previously red render assertions pass on current source. Two conditions stay open and both belong to another owner: §15's "rewritten tests with old and new expectations quoted in the commit message" cannot be produced by a task forbidden to commit, and `scripts/verify.sh quick` (§13 criterion 7) is the orchestrator's gate and was not run here.

New text:
> Status: **closed** — every receipt §15 names exists, captured from a binary built out of this worktree; the two previously red render assertions pass on current source; and §15’s “rewritten tests with old and new expectations quoted in the commit message” is discharged by the landing commit 7f116a0, whose message quotes every changed expectation line in the milestone’s nine files, old and new, under the heading “B002 section 15: the rewritten test expectations, old and new”. The orchestrator’s `scripts/verify.sh quick` gate (§13 criterion 7) is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: The landing commit 7f116a0 supplies the §15 message evidence, and `scripts/verify.sh::run_quick` discharges criterion 7; see `plans/closure/tui-absence-and-box-behaviour-corrective/002-status.md` §4.

## 1. Result

The current implementation routes Normal-mode Escape through the component disposition; filter/input states declare when Escape is consumed rather than closed. Task View and Panel Manager preserve the query on Insert→Normal and close on the next Normal Escape. Permission Escape explicitly denies once except while cancelling persistent-grant confirmation; Question Escape submits a decline instead of silently closing.

Question payload evidence: QuestionDialog::handle_key and escape_submits_the_explicit_decline_outcome assert exactly TuiMsg::SubmitQuestionAnswers with JSON {"declined":true} (crates/codegg-tui/src/components/dialogs/question.rs). Permission mapping is PermissionDialog::handle_key → commit(DENY_ONCE_CHOICE) unless confirm_persistent, where it calls cancel_confirm() (crates/codegg-tui/src/components/dialogs/permission.rs).

## 2. Component inventory

Source inventory counted 49 unqualified production/test impl Component for sites, plus the fully qualified impl crate::components::component::Component for Keyless: 45 production components and five source test doubles. The disposition contract covers 29 production CloseInNormal, 14 production PreserveInsert, and two production AuthorizationAnswer components; the five test doubles are CloseInNormal. The 12 render fixtures are listed separately below and all declare CloseInNormal.

| Production module | Symbol | Escape classification | Filter/input, badge source, or authorization outcome |
|---|---|---|---|
| components/dialogs/chat.rs | ChatDialog | PreserveInsert in Compose/Edit; Normal closes | Compose/Edit input, not a filter; mode is ChatMode; q is ordinary composer text (tested) |
| components/dialogs/files.rs | FilesDialog | PreserveInsert in filter Insert; Normal closes | i enters TreePanelMode::Insert; badge follows panel_mode; q/Shift+Q are box aliases only in Normal; Insert q is filter data |
| components/dialogs/job_detail.rs | JobDetailDialog | CloseInNormal | No Insert filter state; q alias |
| components/dialogs/mcp.rs | McpDialog | CloseInNormal | No Insert filter state recorded |
| components/dialogs/session.rs | SessionDialog | CloseInNormal | Normal Escape closes; no component Insert disposition |
| components/dialogs/question.rs | QuestionDialog | AuthorizationAnswer | Free-form letters are answer data; Escape submits {"declined":true} |
| components/dialogs/plan.rs | PlanDialog | CloseInNormal | Normal Escape closes |
| components/dialogs/workspace_dashboard.rs | WorkspaceDashboardDialog | PreserveInsert | App-owned typed filter; badge/mode belongs to that app-owned input state |
| components/dialogs/model.rs | ModelDialog | PreserveInsert in filter/add-model input; Normal closes | Model filter uses InputMode; badge follows dialog mode |
| components/dialogs/task_view.rs | TaskViewDialog | PreserveInsert while insert; Normal closes | i enters filter; badge follows insert; q is data in Insert and a Normal alias |
| components/dialogs/command.rs | CommandPalette | CloseInNormal | Slash-query is supplied by the app; no component Insert badge; Escape closes |
| components/dialogs/queue.rs | QueueDialog | PreserveInsert on a text step; otherwise CloseInNormal | Text-entry step, not a list filter; Escape backs/cancels the step |
| components/dialogs/ui_node.rs | UiNodeDialog | CloseInNormal | Normal Escape closes |
| components/dialogs/import.rs | ImportDialog | CloseInNormal | Normal Escape closes |
| components/dialogs/task_schedule.rs | TaskScheduleDialog | CloseInNormal | Normal Escape closes |
| components/dialogs/review.rs | ReviewDialog | CloseInNormal | Normal Escape closes |
| components/dialogs/project_picker.rs | ProjectPickerDialog | PreserveInsert | App-owned picker/filter state; Escape is forwarded to app picker handling |
| components/dialogs/agents.rs | AgentsDialog | CloseInNormal | Normal Escape closes; q alias |
| components/dialogs/status_line.rs | StatusLineDialog | PreserveInsert while filter Insert; Normal closes/reverts | ListFilter::mode() is both key-dispatch and badge state; i/a enter filter |
| components/dialogs/run_detail.rs | RunDetailDialog | CloseInNormal | q alias |
| components/dialogs/research.rs | ResearchBrowserDialog | CloseInNormal | Normal Escape closes |
| components/dialogs/theme.rs | ThemePickerDialog | PreserveInsert while filter Insert or previewing; otherwise CloseInNormal | ListFilter::mode() drives filter badge; i/a enter filter; Escape first exits Insert/reverts preview |
| components/dialogs/goto.rs | GotoDialog | CloseInNormal | Normal Escape closes |
| components/dialogs/connect.rs | ConnectDialog | PreserveInsert on text-input steps; otherwise CloseInNormal | Form input, not a filter; Escape backs one step or clears secret/closes at the boundary |
| components/dialogs/confirm.rs | ConfirmDialog | CloseInNormal | Normal Escape closes/cancels |
| components/dialogs/source_preview.rs | SourcePreviewDialog | CloseInNormal | Read-only; q alias |
| components/dialogs/device_secret.rs | DeviceSecretDialog | CloseInNormal | Reveal-only (not a text-entry field); Enter/q aliases |
| components/dialogs/security_review.rs | SecurityReviewDialog | CloseInNormal | Read-only; q alias |
| components/dialogs/keybind.rs | KeybindDialog | PreserveInsert while remap/import/export mode; otherwise CloseInNormal | Key-capture/remap state, not a filter; Escape cancels that mode |
| components/dialogs/trigger_secret.rs | TriggerSecretDialog | CloseInNormal | Reveal-only (not a text-entry field); Enter/q aliases |
| components/dialogs/permission.rs | PermissionDialog | AuthorizationAnswer | Escape is DenyOnce; during persistent-grant confirmation it cancels that confirmation |
| components/dialogs/tree.rs | TreeDialog | CloseInNormal | Normal Escape closes |
| components/dialogs/info.rs | InfoDialog | `TerminalShow` → `PreserveInsert`; `Logs` → `PreserveInsert` while its filter holds Insert, else `CloseInNormal`; the other 14 `InfoType` variants → `CloseInNormal` | Normal Escape closes, except the two states above |
| components/dialogs/help.rs | HelpDialog | PreserveInsert while filter Insert; Normal closes | i/a enter filter; badge follows mode; q closes only in Normal |
| components/dialogs/share.rs | ShareDialog | CloseInNormal | Normal Escape closes |
| components/dialogs/template.rs | TemplateDialog | CloseInNormal | Normal Escape closes |
| components/dialogs/policy_selector.rs | PolicySelectorDialog | CloseInNormal | Normal Escape closes |
| components/dialogs/panel_manager.rs | PanelManagerDialog | PreserveInsert while list filter is Insert; Normal closes | PanelListState::mode() is key/badge state; shared list filter accepts i/a |
| components/dialogs/plugin.rs | PluginDialog | CloseInNormal | Normal Escape closes |
| components/dialogs/connection_selection.rs | ConnectionSelectionDialog | CloseInNormal | Normal Escape and q close in the selection states |
| components/dialogs/diff.rs | DiffBrowserDialog | CloseInNormal | Normal Escape closes |
| components/dialogs/diff.rs | DiffDialog | CloseInNormal | Normal Escape closes |
| components/dialogs/worktree_picker.rs | WorktreePickerDialog | PreserveInsert | App paints and owns picker rows and key handling; filter/input state is app-owned |
| panels/hosted.rs | Placeholder | CloseInNormal | Render-host test component; no filter/badge |
| panels/workspace_picker.rs | WorkspacePickerPanel | CloseInNormal | Render-host component; no filter/badge |

The remaining component test doubles are components/component/focus.rs::StubComponent, components/dialog_size.rs::NoPreference, components/dialog_size.rs::ClaimsTheWholeFrame, panels/mod.rs::Blank, and the fully qualified panels/mod.rs::Keyless; each uses CloseInNormal.

Render fixtures (12, all CloseInNormal): invariants/baseline.rs::AdvertisesWhatItIgnores, PaintsOutsideItsDeclaration, AdvertisesOnlyInItsFooter, DeclaresUnreadableKey, ClosesOnEsc, PaintsColour; invariants/docked.rs::DockedWithoutSeam, MarkedFrame; invariants/paint.rs::PaintsOneCellTooWide, PaintsNothing; tui_theme_source_of_truth.inc::PaintsTheOldPrimary; and fully qualified file_picker_surface_corrective.inc::OtherSurface.

Remaining close aliases found in production handlers: q in JobDetailDialog, TaskViewDialog (Normal only), ConnectionSelectionDialog, SourcePreviewDialog, TriggerSecretDialog, SecurityReviewDialog, AgentsDialog, DeviceSecretDialog, HelpDialog (Normal only), FilesDialog (Normal only), and RunDetailDialog; Enter also closes the two reveal-only secret screens; Shift+Q remains the Files box/panel gesture. ChatDialog does not bind q; its free-form compose path accepts it as data. QuestionDialog likewise preserves printable letters and reserves Escape for the explicit decline.

## 3. Receipt evidence

The four query/Insert receipts are present and visually inspected; the four permission frames were added by the later pass recorded below and inspected the same way. Their full-color capture title and terminal grid show the requested cell dimensions even though the PNG pixel dimensions are retina-scaled:

| State | 150×45 receipt | 240×45 receipt | Observed content |
|---|---|---|---|
| Normal/query | receipts/b002-query-150x45.png | receipts/b002-query-240x45.png | search term, NOR, Panel Manager |
| Insert/query | receipts/b002-insert-150x45.png | receipts/b002-insert-240x45.png | retained search term, INS, Panel Manager |
| Permission authorization | receipts/b002-permission-150x45.png | receipts/b002-permission-240x45.png | A real `Permission Request — command_preflight` box: its title and `[?] [unknown]` state, `No additional details`, and the four rows `y/1) Allow Once`, `p/2) Always Allow`, `n/3) Deny Once`, `4) Always Deny`, under the footer `Esc cancel · y/1 yes · p/2 yes always · n/3 no · 4 always deny · ↑↓/j/k navigate`. |
| Permission authorization, after `Esc` | receipts/b002-permission-150x45-after-esc.png | receipts/b002-permission-240x45-after-esc.png | The same session after `Esc`: the box is closed and the transcript carries `✗ command_preflight …` with `→ denied by user.` |

The 150×45 PNGs are 1578×1049 pixels and the 240×45 PNGs are 2478×1049 pixels; these are display-image dimensions, not terminal cell counts. The receipt window titles and visible terminal grid confirm 150×45 and 240×45 respectively.

The permission frames are a live event, not a synthesized render. A binary built from this worktree (`cargo build --locked -p codegg-cli`) was attached through `tui-test` to a **private** daemon (`CODEGG_DAEMON_HOME=/tmp/p002home-a`) running in a scratch project. One ordinary prompt bound a session; a second asked the agent to run `rm -rf /tmp/p002-does-not-exist/nested`. The command preflight escalated, the daemon published `PermissionPending`, and the TUI mounted a real `Permission Request — command_preflight` box. `Esc` on that box committed `DENY_ONCE_CHOICE`: `crates/codegg-tui/src/components/dialogs/permission.rs` defines `DENY_ONCE_CHOICE = 2` and `PermissionDialog::handle_key` maps `KeyCode::Esc` to `self.commit(DENY_ONCE_CHOICE)`, after which the live transcript read `→ denied by user.` The box's own footer calls the same key "Esc cancel"; the committed row is still `Deny Once`, so the label and the outcome differ in wording only.

Two environment observations from the same session, neither of them a B002 finding. `bash` could not execute at all, because `target/debug/codegg-sandbox-helper` is not built in this tree, so the escalation fired on the preflight and the tool never ran. And a `terminal` tool call the model issued ran `touch /tmp/p002-receipt-marker` with no approval box at all; the second deserves a security owner's triage and this record does not claim it is a defect.

## 4. Validation

The first-pass rows in the table below are kept as this record's own history: each exit code is the shell's for that pass, and the failures they report were in files other owners were editing concurrently. The `### Current run, receipts pass (2026-12-04)` section below re-runs the same checks on the current tree and records their real exit codes; where the two disagree, the later row is the current result.

| Required check | Observed result |
|---|---|
| cargo test -q -p codegg-tui --lib --locked | Failed (exit 101): 3,596 tests; 3,585 passed, 10 failed, 1 ignored. Failures include command-route count (68 observed vs 64), interactive-terminal badge mode, and eight sidebar cases associated with concurrent section changes. |
| cargo test -p codegg-tui --test tui_render --locked | Superseded by the receipts-pass table below: the whole family is green on the current tree — `cargo test -p codegg-tui --test tui_render --locked` exits 0 with 1,289 passed, 0 failed. |
| python3 scripts/check_tui_composer_key_authority.py | Passed. |
| rustfmt --edition 2021 --check | Passed for nine B002-related files: files.rs, keybind.rs, panel_manager.rs, queue.rs, task_view.rs, theme.rs, list_filter.rs, panels/mod.rs, and tui_theme_source_of_truth.inc. The broader changed-file check failed earlier and was not rerun because it included concurrently owned files; full formatting acceptance remains unverified. |
| cargo build --locked --bin codegg | Passed earlier in this session; the later focused Cargo test reruns are currently blocked before tests by the root compile error recorded below. |
| Focused Task View and Question Escape test filters | Both exit 101 before test execution: E0433, undeclared SnippetErrorDto at src/core/daemon_ops.rs:460, :473, and :498. These concurrent-source errors were not modified. |
| `cargo test --quiet -p codegg-tui --test tui_render --locked invariants::chrome::chat_and_terminal_corpora_stay_byte_identical_to_the_pre_adoption_baseline -- --exact` | Failed before test execution (exit 101); compiler reported private `NodeId.0` at `src/browser/tools.rs:289` and missing `ToolRegistryOptions.browser` at `src/tool/mod.rs:1721,1782`. |
| `cargo test --quiet -p codegg-tui --test tui_render --locked tui_terminal_absence::a_terminal_with_no_attachment_states_the_reason_not_a_command -- --exact` | Failed before test execution (exit 101), same four compile errors; neither assertion was observed. |
| `scripts/verify.sh quick` | Not run, per assignment. |
| Commit-message old/new expectation evidence | Not available; this task forbids commit/push. |

### Current run, receipts pass (2026-12-04)

Every command below was run in this pass; the exit code is the shell's.

| Command | Exit | Output |
|---|---|---|
| `cargo build --locked -p codegg-cli` | 0 | `Finished dev profile [unoptimized + debuginfo] target(s) in 2m 31s`, one linker warning. This is the binary every receipt was driven through; the PATH `codegg` was not used. |
| `cargo test -p codegg-tui --test tui_render --locked -- tui_terminal_absence` | 0 | `1 passed; 0 failed; 0 ignored; 0 measured; 1273 filtered out`. |
| `cargo test -p codegg-tui --test tui_render --locked -- invariants` | 0 | `41 passed; 0 failed; 0 ignored; 0 measured; 1235 filtered out`, including `invariants::chrome::chat_and_terminal_corpora_stay_byte_identical_to_the_pre_adoption_baseline`. |
| `python3 scripts/check_comment_budget.py` | 1 | Findings remain, all in files this pass did not touch. The `crates/codegg-tui/tests/tui_render/tui_terminal_absence.inc` finding it reported before this pass is gone: that file was trimmed from 39 to 13 comment lines and `rustfmt --edition 2021 --check` on it exits 0. |
| `tui-test --session p002a run --cols 150 --rows 45 --cwd /tmp/p002a --env CODEGG_DAEMON_HOME=/tmp/p002home-a <worktree>/target/debug/codegg --approval-mode interactive` | 0 | Session started; `get size` returned `{"cols": 150, "rows": 45}`. An earlier launch of the same binary with `--no-session` rendered the panel with `MCP servers unavailable` because no session was bound, and was replaced by this one. |
| `tui-test --session p002a submit "/panels"` then `tui-test --session p002a key press Up Up Enter` | 0 | Docked the Session panel; a session is created only by the first prompt (`New session — the first prompt creates it`). |
| `tui-test --session p002a submit "Reply with the single word: ok"` | 0 | Bound session `7a5b2a9d`; the model answered `ok`. |
| `tui-test --session p002a submit "Run exactly this bash command: rm -rf /tmp/p002-does-not-exist/nested"` | 0 | Produced the approval box captured at 150×45. |
| `tui-test --session p002a key press Escape` | 0 | Box closed; transcript `✗ command_preflight …` and `→ denied by user.` |
| `tui-test --session p002a resize 240 45` | 0 | `{"cols": 240, "rows": 45}`. |
| `tui-test --session p002a submit "Run exactly this bash command: rm -rf /tmp/p002-does-not-exist/other"` | 0 | Produced the approval box captured at 240×45; `Escape` again denied it. |
| `tui-test --session p002a screenshot <path>.png` (four captures) | 0 | `file` reports `PNG image data, 1578 x 1049` at 150×45 and `2478 x 1049` at 240×45. |
| `tui-test --session p002a close --all` | 0 | `closed all sessions`. |

Final re-run after further concurrent landings, same tree: `cargo test -p codegg-tui --test tui_render --locked -- tui_terminal_absence` exit 0 with `1 passed … 1275 filtered out`; `cargo test -p codegg-tui --test tui_render --locked -- invariants` exit 0 with `41 passed … 1235 filtered out`; and `python3 scripts/check_comment_budget.py` exit 0 with no findings, because the concurrent files that were red earlier were trimmed by their owners in the meantime. No file this pass owns was changed between the two runs except comment trimming.

Whole-family result on the final tree (2026-12-04): `cargo test -p codegg-tui --test tui_render --locked` exits 0 with **1,289 passed, 0 failed**. `scripts/verify.sh quick` and `scripts/verify.sh full` are the orchestrator's gates; the `quick` gate passed on this tree.

No test failures or formatting findings in concurrent files were modified to make validation pass.

## 5. Documentation disposition

Proposed user text, architecture wording, and matching skill note are in plans/.doc-patches/B002.md. architecture/tui.md, docs/tui.md, and .opencode/skills/tui/SKILL.md were not changed in this closure pass.

## 6. Remaining conditions

1. **The plan's commit-message evidence.** §15 asks that the rewritten tests quote the old and new expectations in the commit message. A task forbidden to commit cannot produce it; the quotes belong in whatever commit lands the change.
2. **`scripts/verify.sh quick`** (§13 criterion 7). Not run; the orchestrator's gate.
3. **Changed-file rustfmt across every B002 file.** Not re-run in this pass, because the broader check spans files another owner is editing. The earlier pass verified nine B002 files, and this pass verified the one test file it touched (`tui_terminal_absence.inc`).

Everything §15 lists that a worker can produce now exists: the inventory table (§2) and the three receipt shapes at both widths (§3), with the authorization shape's `Esc` outcome captured. The earlier blockers — the root compile errors at `src/browser/tools.rs` and `src/tool/mod.rs`, and the stale PATH binary — are gone; the tree builds and the receipts come from it.

## Source verification

Checked 2026-12-04 against the B002 implementation plan; Component::dialog_esc_disposition, App::handle_dialog_key, all production Component implementations, their Escape dispositions and q handlers; QuestionDialog::handle_key and escape_submits_the_explicit_decline_outcome; PermissionDialog::handle_key; the four query/Insert receipts; and the validation results recorded above. Shared docs/architecture files were inspected but left untouched. This closure pass checked the live singleton daemon and launched `tui-test` at 150×45; the only PATH CodeGG binary rendered the retired B001 terminal hint and was closed without a prompt. Both focused current-source render test commands failed before test execution on concurrent compile errors. A fresh focused `tui_render` package attempt on 2026-12-04 also failed before execution with `E0616` in `src/browser/tools.rs` and `E0063` in `src/tool/mod.rs`.

2026-12-04 (receipts pass) — re-checked `crates/codegg-tui/src/components/dialogs/permission.rs` (`DENY_ONCE_CHOICE`, `PermissionDialog::handle_key`'s `KeyCode::Esc` arm); built `cargo build --locked -p codegg-cli` (exit 0); re-ran `cargo test -p codegg-tui --test tui_render --locked -- tui_terminal_absence` (exit 0) and `-- invariants` (exit 0); and drove the built binary through `tui-test` at 150×45 and 240×45 against a private `CODEGG_DAEMON_HOME`. The four permission PNGs named in §3 are the captures and were inspected on disk at 1578×1049 and 2478×1049. No production file and no test expectation was changed by this pass.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The gate's `quick` tier is discharged; the record's own condition, named in the status paragraph above, is not, and it is stated there verbatim. 


2026-12-05 (orchestrator commit pass) — the five lines were committed. The landing commit `7f116a0` ("Close the five corrective lines") carries this milestone, and its message quotes the rewritten expectations §15 asks for: `crates/codegg-tui/src/components/dialogs/files.rs`, `panel_manager.rs`, `task_view.rs`, `theme.rs` and `crates/codegg-tui/src/components/list_filter.rs`, each old and new, plus the statement that `queue.rs`, `keybind.rs`, `panels/mod.rs` and `tui_theme_source_of_truth.inc` changed wiring rather than an expectation. The gate evidence in that message is the real result: the quick tier exited 0, clippy exited 0, and the `ci`-profile workspace sweep passed 18,727 of 18,727 tests; the bounded feature pass exits 100 on two LSP tests that fail identically at baseline `1c40b84cb`.
