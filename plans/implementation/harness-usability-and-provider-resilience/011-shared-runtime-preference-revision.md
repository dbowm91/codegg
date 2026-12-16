# Harness Usability and Provider Resilience Milestone 011 — Shared runtime-preference revision adoption

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/011-status.md`

Repository baseline: `work/workorder2-20261215` at `03a3dbb24`

Source roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/000-long-term-specification.md#30-completion-criteria`

Applicable ADRs:

- `plans/adrs/ADR-0097-sandbox-scoped-approval-policy-and-live-mode-changes.md`

Original plans and closures:

- `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
- `plans/implementation/harness-usability-and-provider-resilience/007-approval-policy-and-live-mode.md`

Primary class: invariant

## 1. Objective

Keep every TUI compare-and-set cache for the daemon's runtime preferences synchronized with the
shared `runtime_preferences.revision`, so a successful preference write on one axis (reasoning,
model selection, task model, approval/sandbox/network) cannot make the next write on another axis
fail with `preference_conflict`.

## 2. Why this milestone is ready

Live Plan 009 WP D attempt 3 reproduced the defect in isolated state: after `/reasoning` moved the
daemon row to revision 3, `/approval yolo` during the active turn was rejected with
`preference_conflict` because the TUI sent the stale policy-cache revision. The probe preserved in
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-d-live-approval-attempt3-failed/probe/`
shows the same rejection after a single `/reasoning` write. The daemon contract and store already
exist; the fix is frontend-local with no protocol or storage change.

## 3. Current implementation evidence

- `crates/codegg-core/src/approval.rs::RuntimePreferenceStore` stores approval mode, sandbox
  profile, network intent, last model, task model and reasoning selection in one
  `runtime_preferences` row under one revision. `set_policy`,
  `set_model_and_reasoning_preference`, `set_reasoning_selection` and
  `set_task_model_preference` each compare-and-set that same revision and bump it.
- `src/core/daemon_ops.rs` maps a stale expected revision to `preference_conflict`.
- The TUI held separate revision caches: `App::ui_state.reasoning_preference_revision`,
  `App::policy_ui.cached.revision`, and `App::prompt_state.task_model_choice.revision`.
  `crates/codegg-tui/src/commands/reasoning.rs` (`apply_preference_updated`,
  `apply_preference_loaded`), `commands/policy.rs` (`apply_snapshot_loaded`,
  `apply_policy_updated`) and `app/mod.rs` (`apply_model_select_persisted`) updated only
  their own cache. `commands/work_orders.rs` discarded the revision returned by
  `TaskModelPreferenceSet` (`TuiCommand::TaskModelPrefSaved` carried no revision).
- Existing tests exercised one axis per cache and never a reasoning write followed by an approval
  write (or the reverse) in one TUI process, so the split cache went unnoticed.

## 4. Invariants that must not regress

- The daemon remains the compare-and-set authority. A genuinely stale write still fails with
  `preference_conflict`, and a failed write leaves the previous cached policy and display intact.
- Cached revisions and displays are adopted only from daemon-confirmed responses, never from a
  local guess. Refusals are surfaced as before.
- Revision adoption is monotonic; a late completion carrying an older revision never moves any
  cache backwards.
- Approval/sandbox confirmation requirements, warning text, pending-permission dismissal and
  snapshot refresh behavior are unchanged.
- No wire, storage or daemon change; the OpenScale key and live isolation rules are untouched.

## 5. Scope

### In scope

- One TUI adoption seam, `App::adopt_runtime_preference_revision`, updating the reasoning,
  policy and task-model caches together.
- Calling that seam from every runtime-preference read/write completion in the TUI, including the
  task-model persist completion after plumbing its returned revision through
  `TuiCommand::TaskModelPrefSaved`.
- Focused regression tests for reasoning→policy, policy→reasoning, model→policy/task-model,
  task-model→policy/reasoning, and monotonic adoption.
- A concise `architecture/tui.md` note on the shared revision rule plus dated source verification.

### Explicitly out of scope

- Changing `RuntimePreferenceStore`, the protocol DTOs or the daemon CAS semantics.
- Splitting or versioning per-axis revisions.
- Plan 009 live acceptance runs, agentfindings iterations and other findings from those runs.

## 6. Required production changes

### Frontend or operator surface

- Add `App::adopt_runtime_preference_revision(&mut self, revision: u64) -> u64` in
  `crates/codegg-tui/src/app/mod.rs`: compute the maximum of the incoming revision and every
  existing runtime-preference cache (reasoning, cached policy view, task-model choice); write that
  value to all existing caches; return it.
- Call the seam from `commands/reasoning.rs::apply_preference_updated` and
  `apply_preference_loaded`; `commands/policy.rs::apply_snapshot_loaded` and
  `apply_policy_updated` (stamp the adopted revision onto the replaced policy view); and
  `App::apply_model_select_persisted`.
- Call the seam from `commands/work_orders.rs::apply_task_model_prefetched`,
  `apply_sheet_prefetched` and `apply_task_model_pref_saved`; add `revision: Option<u64>` to
  `TuiCommand::TaskModelPrefSaved` (`app/commands.rs`), populate it from the
  `ApprovalPreference` response, and pass it through `runtime/command_dispatch.rs`.

### Documentation and static guards

- Update `architecture/tui.md` beside the `/reasoning` write path to state the shared-revision
  adoption rule and append a dated source-verification note.
- No guard manifest or generated asset changes are expected.

## 7. Ordered work packages

### Work package A — Adoption seam and call sites

Intent: every daemon-confirmed runtime-preference revision reaches every TUI cache.

Required changes: the seam and the call sites listed in §6.

Acceptance evidence: focused tests pass and the compiled TUI sends the updated expected revision
on the next cross-axis write.

### Work package B — Regression tests

Intent: pin the defect and the monotonic invariant.

Required changes: tests named in §10.

Acceptance evidence: the new tests fail if any handler stops adopting the shared revision.

### Work package C — Live rerun and closure

Intent: rerun Plan 009 WP D on the fixed binary and close this corrective.

Acceptance evidence: rebuilt candidate binary at the committed fix, fresh isolated live mid-turn
`/approval` receipt reaching `yolo · workspace-write` with max reasoning, and a closure record.

## 8. Failure, cancellation, restart, and contention semantics

A rejected preference write still reports its typed error; the policy cache is not replaced by a
refused update. Stale completions are dropped by the existing request generation guards before
adoption; a response that is accepted can only raise a cache, never lower it. Genuine concurrent
writers from different frontends still race on the daemon CAS and one receives
`preference_conflict`. Restart reloads the daemon row and the first snapshot/reasoning read seeds
all caches to the same revision.

## 9. Compatibility and migration

No storage or wire schema migration. `TuiCommand::TaskModelPrefSaved` is an internal TUI command;
its new optional revision field is populated from the existing `ApprovalPreference` DTO. Older
daemon responses without a new field are unaffected.

## 10. Required tests

### Focused unit tests

- `crates/codegg-tui/src/lib.rs`: `reasoning_write_refreshes_policy_revision_for_the_next_approval_change`
  (reasoning write adopts into the policy cache and the next approval confirmation carries it).
- `crates/codegg-tui/src/commands/reasoning.rs`:
  `a_policy_update_refreshes_the_expected_revision_for_the_next_reasoning_write` (policy write
  adopts into the reasoning cache; the next `ReasoningPreferenceSet` sends the new expected
  revision and the response revision returns to the policy cache).
- `crates/codegg-tui/src/lib.rs`:
  `model_and_task_model_writes_adopt_across_the_shared_preference_revision` (model select and
  task-model persist adopt across all three caches; an older late revision does not move a cache
  backwards).
- Existing reasoning, policy and work-order tests.

### Integration tests

- Plan 009 WP D isolated `tui-test` driver rerun against the rebuilt binary.

### Contention and cancellation tests

- The daemon CAS refusal path is unchanged and remains covered by the existing policy conflict and
  reasoning refusal tests.

### Security and negative tests

- No new secret-bearing surface; the live rerun keeps the runtime-only key extraction and key-leak
  audit from Plan 009.

## 11. Required verification commands

```bash
cargo fmt --all -- --check
cargo test -p codegg-tui --lib --locked -- revision --test-threads=1
cargo test -p codegg-tui --lib --locked -- commands::reasoning::tests
cargo test -p codegg-tui --lib --locked -- task_model --test-threads=1
cargo build --bin codegg --locked
scripts/verify.sh quick
```

Do not run `scripts/verify.sh full` per the work order. Do not claim commands not actually run.

## 12. Documentation updates

- `architecture/tui.md` shared runtime-preference revision adoption rule and dated source
  verification.
- `plans/registry.md` registration and closure entry.
- `plans/closure/harness-usability-and-provider-resilience/011-status.md` closure record.

## 13. Acceptance criteria

- A successful reasoning, model-selection, task-model or policy/network write updates every TUI
  compare-and-set cache to at least the returned revision.
- A subsequent write on any other preference axis carries the current revision and is not refused
  with `preference_conflict` in a single TUI process.
- Failed writes and genuinely stale concurrent writes still surface `preference_conflict` and keep
  the prior cached policy.
- The live Plan 009 WP D flow succeeds with `/reasoning` max followed by mid-turn `/approval yolo`.

## 14. Stop conditions

- A required fix would change the daemon CAS contract, wire DTOs or storage schema: stop and
  report rather than expanding scope.
- A guard fails because a manifest would need hand-editing or a test would need weakening: stop and
  report.
- Live OpenScale is unavailable or rejects the key: record external unavailability on the WP D
  rerun rather than substituting another provider/model.

## 15. Closure evidence required

Focused test output, formatted tree, `scripts/verify.sh quick` result, rebuilt binary identity,
fresh WP D live receipt with model/reasoning/mode/timings and key-leak audit, and the closure
record.

## 16. Handoff notes

Candidate worktree is `/Users/davidbowman/projects/codegg/.worktrees/s007cand` on
`work/workorder2-20261215`. Preserve the failed WP D attempts; never print or commit the OpenScale
key. Default shell cwd is a different worktree, so use absolute paths.

## Source verification

Verified 2026-12-16 against the working tree at `03a3dbb24` plus the plan 011 changes:
`crates/codegg-core/src/approval.rs::RuntimePreferenceStore` (`set_policy`,
`set_model_and_reasoning_preference`, `set_reasoning_selection`,
`set_task_model_preference`), `src/core/daemon_ops.rs` (`RuntimePolicySet`,
`TaskModelPreferenceSet`, `ReasoningPreferenceSet` conflict mapping),
`crates/codegg-tui/src/app/mod.rs::adopt_runtime_preference_revision`,
`crates/codegg-tui/src/commands/reasoning.rs::{apply_preference_updated,apply_preference_loaded}`,
`crates/codegg-tui/src/commands/policy.rs::{apply_snapshot_loaded,apply_policy_updated}`,
`crates/codegg-tui/src/commands/work_orders.rs::{apply_task_model_prefetched,apply_sheet_prefetched,apply_task_model_pref_saved}`,
`crates/codegg-tui/src/app/commands.rs::TuiCommand::TaskModelPrefSaved`, and
`crates/codegg-tui/src/runtime/command_dispatch.rs`.
