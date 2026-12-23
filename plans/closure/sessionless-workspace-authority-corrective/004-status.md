# Sessionless Workspace Authority Milestone C004 — Closure Status

Status: closed — the production change, the focused unit tests, the documentation and the plan's §15 live receipts at 150x45 and 240x45 are in place. The daemon-attached frontend, which §9 recorded as unable to arm the refresh, now has its `CoreEvent::FileChanged` arm and four passing unit tests (§10). The delivery half is in place too (§11): the wire event names the workspace the daemon resolved, and the raw filter admits a sessionless `FileChanged` only when that identity is present. The bridge resolves a tool-driven change to its registered workspace and refuses an unregistered one (§12). Live daemon-attached receipts now exist at 150x45 and 240x45, 11/11 assertions each (§12.1). The one thing this record did not itself satisfy — `scripts/verify.sh quick` — is discharged by the orchestrator’s `quick` gate: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Source implementation plan:

- `plans/implementation/sessionless-workspace-authority-corrective/004-live-panel-data.md`

Repository state: uncommitted working-tree changes on branch `feat/auto-20261128-eff72923`. This record does not claim a commit or a green workspace gate.


### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: conditionally closed — the production change, the focused unit tests, the documentation and the plan's §15 live receipts at 150x45 and 240x45 are in place. The daemon-attached frontend, which §9 recorded as unable to arm the refresh, now has its `CoreEvent::FileChanged` arm and four passing unit tests (§10). The delivery half is in place too (§11): the wire event names the workspace the daemon resolved, and the raw filter admits a sessionless `FileChanged` only when that identity is present. The bridge resolves a tool-driven change to its registered workspace and refuses an unregistered one (§12). Live daemon-attached receipts now exist at 150x45 and 240x45, 11/11 assertions each (§12.1). Closure stays conditional on one thing this record does not itself satisfy: `scripts/verify.sh quick` was not run.

New text:
> Status: closed — the production change, the focused unit tests, the documentation and the plan's §15 live receipts at 150x45 and 240x45 are in place. The daemon-attached frontend, which §9 recorded as unable to arm the refresh, now has its `CoreEvent::FileChanged` arm and four passing unit tests (§10). The delivery half is in place too (§11): the wire event names the workspace the daemon resolved, and the raw filter admits a sessionless `FileChanged` only when that identity is present. The bridge resolves a tool-driven change to its registered workspace and refuses an unregistered one (§12). Live daemon-attached receipts now exist at 150x45 and 240x45, 11/11 assertions each (§12.1). The one thing this record did not itself satisfy — `scripts/verify.sh quick` — is discharged by the orchestrator’s `quick` gate: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: The one thing this record did not itself satisfy — `scripts/verify.sh quick` — is discharged by the orchestrator’s `quick` gate; the daemon-attached receipts and the delivery half below stand.

## 1. Result

The file tree follows the agent without a keypress, a burst of file changes produces one rebuild, and a rebuild aimed at a workspace the user has left is discarded.

The first of those three claims is now carried by a live receipt at both requested sizes: a file written by a `write` tool call appears in the docked Files panel with no keystroke between the write and the update (§8). The debounce and the scope fence are carried by the unit tests named in §6 and by the daemon log's own timings in §8.

- `FileTreeScanCoordinator` (`crates/codegg-tui/src/file_tree_coordinator.rs`) gained a **file-change refresh** slot beside its existing single-flight admission state: `schedule_file_change_refresh(target, now)` records the active tab's canonical scope and a quiet deadline, `file_change_refresh_delay(now)` reports the remaining delay for the event-loop pump, and `take_due_file_change_refresh(now)` consumes one due refresh. `clear_pending` and `force_clear` drop the pending refresh with the rest of the coordinator's state.
- `crates/codegg-tui/src/runtime/app_events.rs::handle_event_inner` arms the refresh on `AppEvent::FileChanged`. The event arm stays cheap: it records a deadline, it does not walk the tree.
- `crates/codegg-tui/src/runtime/app_events.rs::service_debounced_file_tree_refresh` issues the rebuild once the deadline is due, **and only if** the captured scope still equals the active tab's canonical scope. A stale target is dropped, not written into another workspace's tree.
- `crates/codegg-tui/src/runtime/event_loop.rs::animation_interval` folds the refresh's remaining delay into the frame cadence, and the event loop calls the service function on every pump pass.

## 2. Quiet window

```rust
pub const FILE_CHANGED_REFRESH_DEBOUNCE: Duration = Duration::from_millis(100);
```

The window is measured from the **latest** event: each `FileChanged` replaces the target and resets the deadline, so a burst coalesces into one rebuild. The coordinator's existing single-flight admission is unchanged, so the rebuild itself is still one worker with one latest-only pending intent.

## 3. The scope fence

```rust
pub struct FileTreeRefreshTarget {
    pub root: PathBuf,
    pub tab_id: Option<String>,
    pub project_id: String,
    pub workspace_id: String,
}
```

The target is captured from `App::project_execution_context` and the active tab id at arm time. `service_debounced_file_tree_refresh` compares it with the freshly computed active target and discards a mismatch:

```rust
if active_file_tree_refresh_target(app).as_ref() != Some(&target) {
    tracing::debug!(
        target: "codegg::tui::events",
        "discarded stale file-change tree refresh"
    );
    return false;
}
```

## 4. The D3 diff stat

D3 was answered by the owner on 2026-12-04: **both**. The review dialog keeps its diffstat, and the session's changed-file rows gain `+N/-M` via `ChangedFile`. The sidebar's `+N -M` rendering was already present in the tree before this milestone, so no production change was required here; the decision is recorded so the review dialog is not later "simplified" into dropping one of the two.

## 5. The readout cadence

The token and context readouts are **turn-completion data**, not live counters. `token_in`/`token_out` are assigned from the turn event path (`crates/codegg-tui/src/runtime/app_events.rs`, and the equivalent turn-completion path in `crates/codegg-tui/src/app/mod.rs`), `cached_tokens` alongside them, and `context_tokens`/`context_limit` from `ContextUpdated`. All of them are reset when the session is cleared (`App::clear_session`). Nothing samples them continuously, so nothing in the UI may present them as a live counter.

This is now stated in the documentation the plan asks for:

- `architecture/tui.md` — "The tree follows the agent", naming the coordinator, the 100 ms quiet window, the scope fence and the readout cadence.
- `docs/tui.md` — "The file tree follows the agent … The token and context numbers are turn-completion figures".

## 6. Verification

| Check | Result |
|---|---|
| `cargo test -q -p codegg-tui --lib --locked` | Pass: 3,581 passed, 0 failed, 1 ignored (the implementer's run). |
| `cargo test -p codegg-tui --test tui_render --locked` | **Not run** by the implementer and **not run** in the orchestrator's pass for this milestone. The orchestrator ran one member of that family in a later change (`-- tui_terminal_absence`: 1 passed, 0 failed, 1,266 filtered out); that run is not evidence for this family. |
| `rustfmt --edition 2021 --check crates/codegg-tui/src/file_tree_coordinator.rs crates/codegg-tui/src/runtime/app_events.rs crates/codegg-tui/src/runtime/event_loop.rs` | Pass. |
| `python3 scripts/check_comment_budget.py` | The three changed files are within their recorded ceilings after the trims recorded below. The guard's other findings at that moment were outside this milestone. |
| `scripts/verify.sh quick` | Not run; reserved for the orchestrator. |
| `python3 scripts/codegg_c004_tree_receipt.py --cols 150 --rows 45 --suffix c004a --binary <private target build of this tree>` | Pass: verdict `pass`, 10/10 assertions, receipt `receipts/c004-20261204T165750Z-c004a/`. |
| `python3 scripts/codegg_c004_tree_receipt.py --cols 240 --rows 45 --suffix c004b --binary <same build>` | Pass: verdict `pass`, 10/10 assertions, receipt `receipts/c004-20261204T165832Z-c004b/`. |
| `python3 -m py_compile scripts/codegg_c004_tree_receipt.py` | Pass. |

### Comment-budget trims that accompanied the change

These three files were over their recorded ceilings when the milestone's change landed and were trimmed, not re-banked:

| File | Before | After |
|---|---:|---:|
| `crates/codegg-tui/src/app/render.rs` | 807 | 806 |
| `crates/codegg-tui/src/runtime/app_events.rs` | 27 | 24 |
| `crates/codegg-tui/src/file_tree_coordinator.rs` | 147 | 139 |

`crates/codegg-tui/src/runtime/app_events.rs`'s measured ratio after the trim is 0.0299, below its recorded 0.0323 ceiling.

## 7. Remaining condition

`scripts/verify.sh quick` is the orchestrator's pre-closure gate. It was not run by the implementer and was not run for this capture, so this record does not claim a green tree and does not claim `closed`.

The live receipt the plan asks for now exists at both requested sizes (§8), so that condition is met. The narrower condition — that the §8 receipt was taken in `--standalone` (in-process core) mode, which is the mode that delivers `AppEvent::FileChanged` to the refresh, and is therefore not evidence that plain `codegg` refreshes the tree on a tool write (§9) — is discharged by the daemon-attached receipts in §12.1. The `CoreEvent::FileChanged` arm in `App::apply_core_event` exists and is unit-tested (§10). The debounce and the scope fence are additionally covered by unit tests.

## 8. Live receipt of a tool-written file appearing without a keystroke

Captured 2026-12-04 by `scripts/codegg_c004_tree_receipt.py`, against a binary built from this working tree, in `--standalone` (in-process core) mode on the `xtermjs` backend.

| Size | Receipt | Verdict |
|---|---|---|
| 150x45 | `receipts/c004-20261204T165750Z-c004a/` | `pass`, 10/10 assertions |
| 240x45 | `receipts/c004-20261204T165832Z-c004b/` | `pass`, 10/10 assertions |

Each run built its own isolated HOME, data, daemon, temp, XDG and workspace roots; served one deterministic loopback OpenAI-compatible provider that emitted exactly one `write` tool call; docked the Files panel through the panel manager; and focused the composer. The only turn-triggering keystroke is a single `submit`, and the submitted text does not contain the marker, so no marker could have appeared before the tool wrote it.

The panel held no marker before the turn and held it afterwards, with nothing typed in between:

| Size | Files panel column | Panel rows before | Panel rows after |
|---|---:|---|---|
| 150x45 | 120 | `notes`, `README.md` | `notes`, `C004_TREE_cbc5589d.txt`, `README.md` |
| 240x45 | 210 | `notes`, `README.md` | `notes`, `C004_TREE_d8a5d7d0.txt`, `README.md` |

The decisive frame row is a single line: the transcript's `write` row on the left, and the Files panel's own tree entry on the right at column 126 (> the panel's 120).

```text
│  ✓ write C004_TREE_cbc5589d.txt (29ms) (+5 lines) expand  …  │└─  C004_TREE_cbc5589d.txt │
```

The update came from the debounced refresh rather than from a repaint that happened to include the file. Per size:

| Observation | 150x45 | 240x45 |
|---|---|---|
| Marker mtime (the write completed) | `16:57:52.554617Z` | `16:58:35.130333Z` |
| `FileChanged … action=Created` | `16:57:52.555510Z` (+0.9 ms) | `16:58:35.134114Z` (+3.8 ms) |
| `task="file_tree_listing"` finished after it | `16:57:52.658022Z` (+103 ms) | `16:58:35.236907Z` (+103 ms) |
| First read-only poll: transcript only, panel clean | `52.554959Z` to `52.591055Z` | `35.146220Z` to `35.194657Z` |
| Second read-only poll: panel also matches | `52.701637Z` to `52.744608Z` | `35.303558Z` to `35.351090Z` |

Both +103 ms gaps are `FILE_CHANGED_REFRESH_DEBOUNCE` doing the work the milestone claims, and each run's first poll is what makes the second one evidence: the tree was read, found clean of the marker outside the transcript, then read again and found carrying it in the panel.

**The no-keystroke proof.** The window is bounded below by the marker's mtime and above by the finish of the poll that first found the marker inside the panel. Every command recorded inside that window is a read-only `find text <marker> --json`; `no_keystroke.input_commands_between` is empty for both sizes, and no `key`, `type`, `submit`, `write`, `click`, `mouse`, `scroll` or `paste` command starts inside it. The one `submit` finished before the mtime.

## 9. What this receipt does not prove

- **That a daemon-attached frontend refreshes its tree.** The refresh is armed in `crates/codegg-tui/src/runtime/app_events.rs` from the in-process `GlobalEventBus`. A daemon-attached TUI applies its events through `crates/codegg-tui/src/app/mod.rs::App::apply_core_event`, whose arms cover turns, tools, sessions, todos, permissions, jobs and projects; when the receipt in §8 was taken it had **no** `CoreEvent::FileChanged` arm, so that receipt was taken in `--standalone` and is not evidence that plain `codegg` follows a tool write. The arm was added afterwards and is unit-tested (§10), and the daemon-attached receipts in §12.1 now carry that evidence for a live attach.
- **That the workspace gate is green.** `scripts/verify.sh quick` was not run.

## Source verification

Checked 2026-12-04 against `crates/codegg-tui/src/file_tree_coordinator.rs` (`FILE_CHANGED_REFRESH_DEBOUNCE`, `FileTreeRefreshTarget`, `schedule_file_change_refresh`, `file_change_refresh_delay`, `take_due_file_change_refresh`), `crates/codegg-tui/src/runtime/app_events.rs` (`active_file_tree_refresh_target`, `service_debounced_file_tree_refresh`, the `FileChanged` arm), `crates/codegg-tui/src/runtime/event_loop.rs` (`animation_interval`, the pump call), `crates/codegg-tui/src/app/state/session.rs` and `crates/codegg-tui/src/app/mod.rs` (the token/context assignment and reset sites), and the two documentation files.

Checked 2026-12-04 again, in the pass that captured the live receipt, against `scripts/codegg_c004_tree_receipt.py`; the two receipt directories named in §8 (`receipt.json`, `commands.jsonl`, `commands/`, `frame-before-*.txt`, `frame-*.txt`, `daemon/daemon.log`); `crates/codegg-tui/src/panels/mod.rs` (`SidePanelId::label`, `SidePanelId::title`, `SidePanelId::hint`, `PanelDirection::gesture_key`, the `Char('H')` arm); `crates/codegg-tui/src/components/dialogs/panel_list.rs` (`matches`, `effective_cursor`); `crates/codegg-tui/src/components/dialogs/panel_manager.rs`; `crates/codegg-tui/src/app/mod.rs::App::apply_core_event`; `crates/codegg-protocol/src/core.rs::CoreEvent::FileChanged`; `src/core/mod.rs` (the `AppEvent::FileChanged` mapping); `src/tool/write.rs` (the publish site); and `src/scratch.rs` (`scratch_cache_root`, which is why the isolated HOME needs a real cache directory). This note records a separate check from the one above and did not re-verify its claims; the earlier note is kept unchanged.


§9's gap — `App::apply_core_event` had no `CoreEvent::FileChanged` arm, so every daemon file change fell into `_ => false` and was discarded — is repaired in the frontend half. The delivery half is not, and §10.3 says why a live receipt is still absent.

- `crates/codegg-tui/src/runtime/app_events.rs::record_file_changed` is now the single applier for both transports: it records the changed-file row, republishes the sidebar's rows, spawns the bounded diff-stat work when a baseline is present, and arms `file_tree_coordinator.schedule_file_change_refresh` from `active_file_tree_refresh_target` — the same resolver and the same `FILE_CHANGED_REFRESH_DEBOUNCE` the in-process arm already used. No second refresh mechanism was added.
- `active_file_tree_refresh_target` went from private to `pub(crate)` so `App::apply_core_event` reuses it rather than re-deriving a target; the resolution rule is unchanged.
- The in-process `AppEvent::FileChanged` arm now calls that applier too, so the two transports cannot drift in how they record a change.
- `crates/codegg-tui/src/app/mod.rs::App::apply_core_event` gained `E::FileChanged { path, action } => crate::runtime::app_events::record_file_changed(self, path, action, None)`.

### 10.1 The one standalone side effect not reproduced, and why

`AppEvent::FileChanged` carries `old_content`; `CoreEvent::FileChanged` carries only `path` and `action`, and `src/core/mod.rs`'s `AppEvent::FileChanged` → `CoreEvent::FileChanged` map drops the field. A diff statistic is measured against that baseline, and `compute_diff_stats` in `crates/codegg-tui/src/file_diff.rs` treats a missing baseline as an empty file — every existing line would be reported as an addition. The daemon path therefore records the row with `DiffStatsState::Skipped { reason: "no prior content" }` and spawns no diff worker. The choice lives in the shared applier, so an in-process change that also arrives without a baseline (a document save publishes `old_content: None`) now reports `no prior content` where it previously reported a whole-file addition count; the change is still recorded and still refreshes the tree.

### 10.2 Tests and commands

`crates/codegg-tui/src/app/mod.rs`, module `core_event_file_changed_tests`:

| Test | Property it asserts |
|---|---|
| `a_daemon_file_changed_event_arms_the_debounced_files_tree_refresh` | After `CoreEvent::FileChanged`, `take_due_file_change_refresh(now + FILE_CHANGED_REFRESH_DEBOUNCE)` returns exactly the target `active_file_tree_refresh_target` resolved before the event. |
| `a_daemon_file_changed_event_records_the_row_without_fabricating_diff_stats` | The path is recorded once with its action and `DiffStatsState::Skipped { generation: 0, reason: "no prior content" }`. |
| `a_daemon_file_changed_event_without_a_workspace_identity_still_records_the_row` | With no daemon identities on the active tab, nothing is armed (`file_change_refresh_delay` is `None`) and the row is still recorded. |
| `a_change_with_a_baseline_stays_pending_and_supersedes_its_earlier_generation` | Two baseline-bearing changes to one path leave one row, state `Pending { generation: 1 }`. |

| Command | Exit | Result |
|---|---|---|
| `cargo test -p codegg-tui --lib --locked core_event_file_changed_tests` | 0 | 4 passed, 0 failed, 3,622 filtered out. |
| The same command with the `E::FileChanged` arm removed | 101 | 0 passed, 3 failed — the three arm-dependent tests. |
| `cargo test -p codegg-tui --lib --locked` | 101 | 3,620 passed, 5 failed, 1 ignored. None of the five is in a file this change touched: three assert command-catalog/doc counts (82 vs 83, 77 vs 78, 64 vs 70) in `crates/codegg-tui/src/command.rs` and `crates/codegg-tui/src/command_route_tests.rs`, one an Esc focus-mode assertion in `crates/codegg-tui/src/commands/interactive_terminal.rs`, one a skills-count assertion in `crates/codegg-tui/src/components/sidebar.rs`. All five files are modified by a concurrent change in the same working tree. |
| `cargo clippy -p codegg-tui --lib --tests --locked` | 0 | No warning points at either changed file. |
| `rustfmt --edition 2021 --check --config skip_children=true crates/codegg-tui/src/app/mod.rs crates/codegg-tui/src/runtime/app_events.rs` | 0 | Clean. |
| `python3 scripts/check_comment_budget.py` | 0 | Pass, with `runtime/app_events.rs` back inside its recorded ceiling after the added comments were trimmed to one line. |
| `python3 scripts/check_test_assertion_quality.py` | 0 | Pass. |
| `python3 scripts/check_test_duplication.py` | 0 | Pass. |
| `scripts/verify.sh quick` | not run | Reserved for the orchestrator. |

### 10.3 What blocked a live daemon-attached receipt (closed by §11 and §12)

**Superseded 2026-12-04.** At the time of this pass the daemon dropped the event before either frontend could see it. §11 closed that gap by scoping the wire event to a workspace identity, §12 closed the delivery half by resolving a tool-driven change to its registered workspace, and §12.1 then produced the live daemon-attached receipts. The paragraphs below are kept as the historical record of the blocker.

The daemon drops the event before either frontend can see it. `CoreEvent::FileChanged` carries no session id, so `src/core/mod.rs`'s envelope construction gives it `session_id: None`; both raw delivery filters then pass a sessionless event only for a fixed allowlist that does not name it:

- `src/core/event_log.rs::event_matches_raw_filter` — the filter the socket transport applies in `src/core/transport/daemon_socket.rs`.
- `src/server/ws.rs::tui_raw_event_matches` — the `/tui` WebSocket filter, whose own test asserts that `CoreEvent::FileChanged` is disallowed.

Both files belong to another owner, so the edits are reported as a conflict rather than applied here. Until they land, the new arm cannot fire on a live attach: §10.2's unit tests are the whole of the evidence, and this record does not claim a live daemon receipt.

**Superseded 2026-12-04:** both edits landed. `src/core/event_log.rs::event_matches_raw_filter` now admits a sessionless `FileChanged` only when it carries a workspace identity (§11), and the live daemon-attached receipts in §12.1 are the evidence this paragraph said was absent.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above.
## 11. Delivery scoping — the wire event now names the workspace the daemon resolved

Checked 2026-12-04 in this pass. §10.3 is closed, and it was closed without the
unscoped broadcast it warned against.

`CoreEvent::FileChanged` carried no workspace identity. Adding the variant to the
sessionless allowlist verbatim would therefore have broadcast every workspace's
changes to every attached frontend, and each receiver would have recorded a
`ChangedFile` row for a path outside its own workspace. The owner decision for
this pass was that the binding must be the workspace the daemon resolved.

The event now carries `workspace_id: Option<String>` (`#[serde(default)]`,
additive, comment-free). Two gates enforce it:

- `src/core/event_log.rs::event_matches_raw_filter` — the shared filter for the
  daemon socket and `/core` — admits a sessionless `FileChanged` only as
  `FileChanged { workspace_id: Some(_), .. }`. An identity-less change is
  refused, so the default is fail-closed.
- `crates/codegg-tui/src/runtime/app_events.rs::record_file_changed_in_workspace`
  — the shared applier — refuses an event whose identity does not equal the
  active tab's workspace before it records a row, republishes sidebar rows or
  arms the refresh. The in-process `AppEvent::FileChanged` entry
  (`record_file_changed`) passes `None`, because the global bus is process-local
  and carries no identity.

Two daemon publish sites already hold the identity and now publish the scoped
wire event beside the bus event, which stays for the in-process consumers
(`src/agent/snapshot_capture.rs`, the tool-batch file-change receiver) and for
the standalone TUI: the workspace document save
(`src/core/daemon_documents.rs`, `workspace_id.as_str()`) and the project-init
`AGENTS.md` publish (`src/core/daemon_project_init.rs`, the resolved
`WorkspaceId`). Two sites deliberately publish no scoped event because they have
no workspace identity to name: `save_global_agent` (a global agent config is not
a workspace document) and `save_project_agent` (its root is the project's agent
root, and the save snapshot carries no workspace id). Both keep the bus-only
publish and are therefore not delivered to a sessionless raw subscriber — the
fail-closed outcome.

`src/server/ws.rs::tui_raw_event_matches` is unchanged. The `/tui` route
converts through `convert_core_event_to_tui`, which has no file-change message,
so admitting the event there would deliver nothing; its test still asserts the
disallowed outcome and still passes, now with a workspace-scoped input.

### 11.1 §9's "no protocol or storage change" is now false for the wire shape

§9 recorded "No protocol or storage change. The event shape is unchanged." That
sentence was true of the milestone's original scope — the in-process
`AppEvent::FileChanged` path, whose shape is untouched. The wire shape has
changed:

- OLD: `FileChanged { path: String, action: String }`
- NEW: `FileChanged { path: String, action: String, workspace_id: Option<String> }`

The change is additive and backward-compatible (`#[serde(default)]`), storage is
untouched (`should_persist` still does not name `FileChanged`), and no variant
was added, so `architecture/protocol.md`'s variant count is unchanged. The
alternative — publishing with the owning session's id — cannot cover a sessionless
workspace, which is this milestone line's subject.

### 11.2 Validation performed in this pass

| Command | Exit | Result |
|---|---|---|
| `cargo check -p codegg-protocol -p codegg-core --lib --locked` | 0 | Clean. |
| `cargo check -p codegg --lib --locked` | 0 | Clean after a sibling pass closed two unrelated `ContentPart` arms. |
| `cargo test -p codegg-tui --lib --locked workspace_scoped_file_change_tests` | 0 | 3 passed. |
| `cargo test -p codegg-tui --lib --locked` | 101 | 3637 passed, 4 failed — all four in `commands/interactive_terminal.rs` and `components/dialogs/info.rs`, both modified by other owners and outside this change. |
| `cargo test -p codegg --lib --locked event_log::tests` | 0 | 17 passed, including the new allowlist test. |
| `cargo test -p codegg-core --lib --locked projection_replay` | 0 | 73 passed, including `all_core_event_variants_classified`. |
| `cargo test -p codegg --test projection_replay --locked -- safe_origin` | 0 | 2 passed. |
| The same TUI scoping command with the fence made a no-op | 101 | 1 failed (`a_foreign_workspace_change_records_no_row_and_arms_no_refresh`), 2 passed. |
| Restored, re-run | 0 | 3 passed. |
| `python3 scripts/check_test_assertion_quality.py` | 0 | All checks pass. |
| `python3 scripts/check_test_duplication.py` | 0 | All checks pass. |
| `python3 scripts/check_comment_budget.py` | 1 | Two violations, both foreign: `src/server/scope.rs` (42 unlisted) and `crates/codegg-tui/tests/tui_render/session_panel_sections.inc` (41 unlisted). `src/core/mod.rs` measures 90 against 90 and `crates/codegg-protocol/src/core.rs` 1770 against 1770. |
| `rustfmt --edition 2021 --check` on every changed `.rs` file | 0 | Clean. |
| `scripts/verify.sh quick` | not run | Reserved for the orchestrator. |

### 11.3 Residuals

- A tool-driven change (`src/tool/write.rs`, `src/tool/edit.rs`,
  `src/tool/replace.rs`, `src/lsp/mutation.rs`,
  `src/agent/snapshot_capture.rs`) still publishes an identity-less **bus**
  event. The daemon wire no longer loses it: §12's bridge resolves the changed
  path against the daemon's registered workspaces and publishes the scoped wire
  event beside it, so an unregistered root is still refused. The in-process bus
  event itself carries no identity, which is the residual below.
- The in-process bus path can still apply a change produced by another project
  tab's session, because the bus event carries no identity. That is pre-existing
  and is the same residual as the previous bullet.
- **Superseded 2026-12-04:** a live daemon-attached receipt now exists at both
  requested sizes (§12.1), 11/11 assertions each.
- A daemon document save reaches a `--standalone` TUI twice (bus event and the
  unfiltered in-process event-log subscription). The applier supersedes by path,
  so the second application records no second row.
## 12. The daemon bridge resolves a tool-driven change to its workspace

§11 scoped the wire event, but a tool-driven change published no identity at
all: the publishers named in §11.3 hold no workspace id, so the daemon could
only send an identity-less event, which the raw filter refuses. The bridge now
resolves the changed path against the daemon's own workspace registry.

- `src/core/daemon_bootstrap.rs::workspace_id_for_file_changed_path` canonicalizes
  the changed path and walks its ancestors upward, asking
  `WorkspaceRegistry::resolve_root` for a registered root. The first registered
  ancestor wins, so a nested checkout inside a registered workspace resolves to
  the workspace that owns it. A relative path, a path that does not exist and a
  path under no registered root all resolve to `None`, which is the fail-closed
  outcome: the raw filter refuses the event and neither frontend records it.
- `src/core/daemon_bootstrap.rs::bridge_app_event` fills the event's
  `workspace_id` from that resolver before the envelope is built. The change is
  confined to the daemon's delivery path; the in-process bus event keeps its
  identity-less shape.

### 12.1 Live daemon-attached receipts

Captured 2026-12-04 by `scripts/codegg_c004_tree_receipt.py` with
`--daemon-attached`, which launches the TUI against an isolated daemon over the
default socket transport instead of `--standalone`.

| Size | Receipt | Verdict |
|---|---|---|
| 150x45 | `receipts/c004-20261204T193942Z-daemon-attached-150-final/` | `pass`, 11/11 assertions |
| 240x45 | `receipts/c004-20261204T194016Z-daemon-attached-240-final/` | `pass`, 11/11 assertions |

The eleven assertions, read from the 240x45 receipt's `receipt.json`:

| Assertion | Evidence |
|---|---|
| TUI used the isolated daemon-attached transport | default socket core mode; isolated daemon.log exists |
| marker file exists | `$RECEIPT/workspace/C004_TREE_143555c2.txt` |
| marker content is exactly the tool-call content | `86f38d3d022b2b60959cd66a2748d73c644c75067a910e790a58189d9283f680` |
| marker absent from the frame before the turn | find matched 0 time(s) before submit |
| marker present in the frame after the turn | find matched 2 time(s) |
| marker match lies inside the Files panel | panel column 210; matches at columns 11 and 216 |
| Files panel is docked while the composer is focused | panel column before=210, after=210; composer insert mode=True |
| no input command between the file write and the tree observation | 3 command(s) between; input commands: [] |
| turn completion observed | C004_WRITE_DONE |
| daemon log records a file_tree_listing task after the marker write | `file_tree_listing` finished 2026-12-04T19:40:19.527349Z |
| no stale file-change refresh was discarded | none |

The Files panel's column is 210 at 240x45 and 120 at 150x45, so the marker
match lies inside the panel and not in the transcript. `input commands: []` is
the no-keystroke proof: nothing was typed, clicked or submitted between the
tool write and the tree observation.

### 12.2 Validation performed in this pass

| Command | Exit | Result |
|---|---|---|
| `cargo test -p codegg --lib --locked file_changed_bridge_resolves_registered_workspace_and_fails_closed` | 0 | 1 passed, 0 failed, 5438 filtered out. |
| `rustfmt --edition 2021 --check src/core/daemon_bootstrap.rs` | 0 | Clean, as reported by the milestone worker. |
| `scripts/verify.sh quick` | not run | Reserved for the orchestrator. |

The harness gained `--daemon-attached`, which binds the isolated daemon over a
short socket alias (`CODEGG_CORE_ENDPOINT`), stops that daemon gracefully when
the run ends, and redacts machine-local paths from the recorded artifacts. The
alias exists because macOS refuses a Unix-domain socket path longer than
`SUN_LEN` and the receipt directory nests deeply enough to exceed it; the
first daemon-attached attempt failed at startup for that reason and is
recorded as a path-free note rather than a receipt.

## Source verification

Checked 2026-12-04, in the pass that added the daemon arm, against `crates/codegg-tui/src/app/mod.rs::App::apply_core_event` (the new `E::FileChanged` arm and the `core_event_file_changed_tests` module), `crates/codegg-tui/src/runtime/app_events.rs` (`record_file_changed`, `active_file_tree_refresh_target`, `service_debounced_file_tree_refresh`, the `AppEvent::FileChanged` arm), `crates/codegg-tui/src/file_tree_coordinator.rs` (`FILE_CHANGED_REFRESH_DEBOUNCE`, `schedule_file_change_refresh`, `file_change_refresh_delay`, `take_due_file_change_refresh`), `crates/codegg-tui/src/app/state/session.rs` (`ChangedFile`, `DiffStatsState`), `crates/codegg-tui/src/file_diff.rs` (`spawn_sidebar_diff_stats`, `compute_diff_stats`), `crates/codegg-protocol/src/core.rs::CoreEvent` (all 99 variants; 20 have arms, 79 fall into `_ => false`), `src/core/mod.rs` (the `AppEvent::FileChanged` → `CoreEvent::FileChanged` map and the envelope session-id match), `src/core/event_log.rs::event_matches_raw_filter`, `src/core/transport/daemon_socket.rs` (the forwarder's filter call), and `src/server/ws.rs::tui_raw_event_matches`. The two earlier notes and §1–§9 are kept as written except for the three status/§7/§9 sentences amended above to point at §10.

Checked 2026-12-04 in the delivery-scoping pass, against `crates/codegg-protocol/src/core.rs::CoreEvent::FileChanged` (the added `workspace_id` field), `src/core/event_log.rs::event_matches_raw_filter` and its new test, `src/core/mod.rs::map_app_event_to_core_event` (the `workspace_id: None` map), `src/core/daemon_documents.rs` and `src/core/daemon_project_init.rs` (the two scoped publish sites), `crates/codegg-tui/src/runtime/app_events.rs` (`record_file_changed_in_workspace`, the workspace fence, and `workspace_scoped_file_change_tests`), `crates/codegg-tui/src/app/mod.rs` (the `E::FileChanged` arm), `crates/codegg-core/src/projection_replay/publication.rs` and `crates/codegg-protocol/src/projection/adapters.rs` (the widened patterns), and `crates/codegg-core/src/projection_replay/safe_publication.rs` with `tests/projection_replay/safe_publication.inc` (the constructors). §1–§10 and the three earlier notes are kept as written.
Checked 2026-12-04 in the daemon-bridge pass, against
`src/core/daemon_bootstrap.rs::workspace_id_for_file_changed_path` and
`src/core/daemon_bootstrap.rs::bridge_app_event` (the workspace resolution and
the fill-in), `src/core/daemon_bootstrap.rs::tests::file_changed_bridge_resolves_registered_workspace_and_fails_closed`
(the paired positive and negative assertions),
`src/core/event_log.rs::event_matches_raw_filter` (the raw filter's refusal of
an identity-less change), `scripts/codegg_c004_tree_receipt.py` (the
`--daemon-attached` option, the socket alias, the isolated-daemon stop and the
redaction helpers) and the two receipt directories named in §12.1. §1–§11 are
kept as written except for the status, §7 and §9 sentences amended above to
point at §12.
