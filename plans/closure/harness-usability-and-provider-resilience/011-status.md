# Harness Usability and Provider Resilience Milestone 011 — Closure Status

Status: closed 2026-12-16

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/011-shared-runtime-preference-revision.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Repository baseline reviewed: `work/workorder2-20261215` at `03a3dbb24`.
Implementation commit: `149615625` — fix(tui): adopt shared runtime preference revision across caches (M011).

## 1. Executive finding

Milestone 011 is closed. The TUI now adopts the daemon's single `runtime_preferences` revision
across its policy, reasoning and task-model compare-and-set caches on every daemon-confirmed
preference read or write, and task-model persistence no longer discards the returned revision.
The Plan 009 WP D live mid-turn `/approval` flow that failed with `preference_conflict` in
attempt 3 now succeeds on the clean `149615625` binary: after three `/reasoning` steps selected
`max`, `/approval yolo` applied while the turn was active, the status line changed to
`yolo · workspace-write`, the tool auto-allowed, and the live provider ledger recorded
`deepseek/deepseek-v4.1-flash|max|ok` with `LEAK_FILES=none`.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Successful preference write on one axis updates every TUI CAS cache | `crates/codegg-tui/src/app/mod.rs::adopt_runtime_preference_revision`; call sites in `commands/reasoning.rs::{apply_preference_updated,apply_preference_loaded}`, `commands/policy.rs::{apply_snapshot_loaded,apply_policy_updated}`, `App::apply_model_select_persisted`, `commands/work_orders.rs::{apply_task_model_prefetched,apply_sheet_prefetched,apply_task_model_pref_saved}`; tests `reasoning_write_refreshes_policy_revision_for_the_next_approval_change`, `a_policy_update_refreshes_the_expected_revision_for_the_next_reasoning_write`, `model_and_task_model_writes_adopt_across_the_shared_preference_revision` | pass | Tests assert both cache values and the actual expected revision carried by the next cross-axis request |
| Task-model persistence returns and adopts its revision | `TuiCommand::TaskModelPrefSaved { revision }` in `app/commands.rs`; populated in `commands/work_orders.rs` from `ApprovalPreference`; dispatched in `runtime/command_dispatch.rs`; adoption asserted by the model/task-model regression test | pass | Failures still warn only and carry `revision: None` |
| Revision adoption is monotonic | `adopt_runtime_preference_revision` takes the maximum of incoming and all cached revisions; regression test feeds a late revision 5 after revision 9 and asserts all three caches remain 9 | pass | Stale completions cannot move a cache backwards |
| Genuine CAS conflicts and refused writes remain unchanged | Existing reasoning refusal test `a_typed_refusal_is_surfaced_rather_than_swallowed` and policy conflict tests pass; `apply_*_updated` still returns on error without replacing the cached view | pass | Daemon remains the authority |
| Live mid-turn `/approval` succeeds after a reasoning write | Receipt `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-d-live-approval/` (`verdict.txt`, `timing.txt`, `db/runtime-preferences-final.txt`, `text/04-live-yolo-mid-turn.txt`, `text/05-live-yolo-result.txt`, `key-leak-audit.txt`) | pass | `runtime_preference_after=yolo|`; revision 4; display `max yolo · workspace-write`; marker observed 54,445 ms after submit; proof requests 1; admission completed; timeouts 0 |
| Documentation and guards | `architecture/tui.md` shared-revision note and dated source verification; `scripts/verify.sh quick` passed after banking the test portfolio | pass | Comment budget passed without editing its manifest; test portfolio banked to 19,540 |

## 3. Production implementation evidence

- `crates/codegg-tui/src/app/mod.rs`: `App::adopt_runtime_preference_revision(&mut self, revision: u64) -> u64`
  computes the maximum of the incoming revision, `ui_state.reasoning_preference_revision`,
  `policy_ui.cached.revision` and `prompt_state.task_model_choice.revision`, writes it to every
  existing cache and returns it; `apply_model_select_persisted` adopts the returned preference
  revision across all caches.
- `crates/codegg-tui/src/commands/reasoning.rs`: `apply_preference_updated` and
  `apply_preference_loaded` call the adoption seam; the reasoning test daemon now records the
  `expected_revision` sent with `ReasoningPreferenceSet`.
- `crates/codegg-tui/src/commands/policy.rs`: `apply_snapshot_loaded` and `apply_policy_updated`
  adopt the returned revision before replacing the cached policy view and stamp the adopted
  revision onto that view.
- `crates/codegg-tui/src/commands/work_orders.rs`: task-model prefetch, sheet prefetch and persist
  completion call the adoption seam; the persist request returns `revision: Some(preference.revision)`
  on success and `None` on refusal/error.
- `crates/codegg-tui/src/app/commands.rs` and `runtime/command_dispatch.rs`: `TaskModelPrefSaved`
  carries `revision: Option<u64>` and forwards it to `apply_task_model_pref_saved`.
- `crates/codegg-tui/src/lib.rs` and `commands/reasoning.rs`: modular regression tests listed above.
- `architecture/tui.md`: shared-revision paragraph beside the `/reasoning` write path and dated
  source verification.
- `docs/test-portfolio.toml`: banked by `python3 scripts/check_test_portfolio.py --bank --reason "M011 shared runtime-preference revision adoption: three focused regression tests for cross-cache revision adoption in TUI policy/reasoning/model/task-model preferences"`.

## 4. Verification executed

### Commands run

```bash
cargo fmt --all -- --check
cargo test -p codegg-tui --lib --locked -- revision --test-threads=1
cargo test -p codegg-tui --lib --locked -- commands::reasoning::tests --test-threads=1
cargo test -p codegg-tui --lib --locked -- task_model --test-threads=1
python3 scripts/check_comment_budget.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
python3 scripts/check_doc_budget.py
python3 scripts/check_planning_corpus_authority.py
python3 scripts/check_plan_corpus_read_authority.py
scripts/verify.sh quick
cargo build --bin codegg --locked
```

### Results

- `cargo fmt --all -- --check`: pass.
- `revision` filter: 19 passed, 0 failed (includes
  `async_cmd_tests::model_and_task_model_writes_adopt_across_the_shared_preference_revision`,
  `async_cmd_tests::reasoning_write_refreshes_policy_revision_for_the_next_approval_change`, and
  `commands::reasoning::tests::a_policy_update_refreshes_the_expected_revision_for_the_next_reasoning_write`).
- `commands::reasoning::tests`: 12 passed, 0 failed.
- `task_model` filter: 2 passed, 0 failed (includes the work-order task-model fallback test).
- Guards listed above passed; `scripts/check_comment_budget.py` passed after compressing the new
  doc comment and a related existing comment; `scripts/verify.sh quick` first reported only the
  test-portfolio ceiling (+3 tests), was re-banked to 19,540 with the sanctioned
  `scripts/check_test_portfolio.py --bank --reason ...`, then passed (`target/verify-quick-plan011.log`).
- `cargo build --bin codegg --locked`: pass; clean tree at `149615625`; binary sha256
  `31dfd3feff12844aa1c3d2bf1cf472762c8eec2f72acd0c8430638e20d86c87c`.
- WP D live receipt: `verdict.txt` records `initial_interactive_policy=true`,
  `turn_active_before_change=true`, `yolo_confirmed_mid_turn=true`,
  `status_updated_to_yolo_during_turn=true`, `live_tool_auto_allowed=1`,
  `live_marker_returned=1`, `proof_requests=1`, `allow_once_not_shown=true`, `ledger_rows=3`,
  `ledger_models=deepseek/deepseek-v4.1-flash`, `ledger_efforts=max`,
  `ledger_outcomes=ok,ok,ok`, `runtime_preference_after=yolo|`,
  `effective_policy_display=yolo · workspace-write`, `turn_admission_status=completed`,
  `timeout_log_lines=0`, `key_leak_audit=LEAK_FILES=none`.
- `db/runtime-preferences-final.txt`: `local-owner|yolo|||{"mode":"effort","level":"max"}|4`.
- Preserved failed predecessors: `wp-d-live-approval-attempt1-failed` (capture timing),
  `wp-d-live-approval-attempt2-failed` (live flow succeeded; transient config-reload toast hid the
  model header at final capture and driver expected a non-empty sandbox column), and
  `wp-d-live-approval-attempt3-failed` (confirming `/approval yolo` after `/reasoning` hit the
  stale-revision `preference_conflict`; its `probe/` confirmed the defect and source diagnosis).

## 5. Invariant review

- **Daemon CAS authority.** No daemon, storage or protocol change; stale writes still receive
  `preference_conflict` and refused updates leave the cached policy intact.
- **Daemon-confirmed display.** Cache adoption happens only after a response is accepted; error
  paths return before adoption.
- **Monotonic cache.** Every cache is raised to the maximum known revision; no late completion can
  lower it.
- **Confirmations unchanged.** The approval confirmation matrix, warning texts, pending-permission
  dismissal and snapshot refresh behavior are untouched and covered by existing tests.

## 6. Failure and recovery review

Failed or stale completions do not replace cached policy; the existing `AsyncUiRequestState`
guards still drop stale completions. Refused task-model persistence stays warn-only with
`revision: None`. A restart reloads the daemon row and the first snapshot/reasoning read seeds all
caches to the shared revision. Genuine concurrent writers still race through the daemon CAS.

## 7. Migration and compatibility review

No storage or wire migration. `TuiCommand::TaskModelPrefSaved` is internal to the TUI and its new
optional revision field defaults to `None` on error paths. Existing TUI behavior on older daemons is
unchanged.

## 8. Security review

The fix touches only frontend state. The live rerun kept the Plan 009 runtime-only key extraction,
masked `/connect` entry, isolated HOME/daemon roots and post-run key audit; the receipt and isolated
state contain no key material (`LEAK_FILES=none`). Only `deepseek/deepseek-v4.1-flash` was used.

## 9. Documentation and operations

- `architecture/tui.md`: shared runtime-preference revision adoption rule and dated source
  verification.
- `plans/registry.md`: M011 row registered active, then closed, with log entries.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: M009 marked active and
  M011 status row added as closed.
- `docs/test-portfolio.toml`: banked to 19,540 with the sanctioned reason.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | When max reasoning came only from config `model_profile.default_reasoning_effort: max` and no runtime reasoning selection was stored, the TUI status line displayed `default` while the ledger recorded effort `max` (attempt 2). | Display-only; explicit `/reasoning` now sets and displays `max` in the passing receipt. | Track under Plan 009 findings/agentfindings; not a blocker for M011. |
| low | In attempt 2 the final capture was covered by a transient `INFO Configuration reloaded` toast; the attempt 4 driver waits for the session model header after the turn before capture. | Driver robustness only. | Retained in the receipt evidence; no product change. |

## 11. Roadmap disposition

Milestone 011 is complete and closed. Milestone 009 remains active and continues with WP B and
WP C on the fixed binary; its WP D acceptance evidence is the clean attempt 4 receipt recorded here.

## 12. Registry updates

- Registry subsystem row updated to M011 closed while M009 remains active.
- Implementation-plan row M011 marked closed with this closure record; M009 row records WP A/WP D
  passed and WP B/WP C pending.
- Roadmap milestone status table row 009 marked active and row 011 added closed with this record.

## Source verification

Verified 2026-12-16 against clean tree `149615625` (implementation), the focused tests and guards
listed in §4, the clean-tree binary sha256 `31dfd3fe…`, and the live WP D receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-d-live-approval/`.
