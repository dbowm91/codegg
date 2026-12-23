# Harness Usability and Provider Resilience Milestone 007 — Closure Status

Status: closed 2026-12-16

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/007-approval-policy-and-live-mode.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Repository baseline reviewed: `work/workorder2-20261215` at `692bfb920`.
Implementation commit: `328334d79` — feat(permission): sandbox-scoped approvals and live mid-turn policy (M007).
Live receipt performed on the clean tree at `328334d79`.

## 1. Executive finding

Milestone 007 is closed. Tool-declared `ToolCategory` is the classification authority:
`PermissionChecker::check_with_category` takes the category from the tool declaration, the name
map is verified against declarations (drift for `math_eval`, `todoread`, `present` and
deterministic tools corrected), permission-free tools do not prompt, and stored Deny still wins.
Preflight escalation is gated on a typed non-`Annotate` finding
(`PreflightDecision::escalation_finding` → `CommandPreflightResult.escalation`), so an
advisory-only run never creates an escalation or overrides stored Allow/Deny. Under `interactive`
and `automatic`, read-only tools and structured workspace reads/writes inside the authorized roots
proceed without prompting when the sandbox profile permits the operation, while paths outside the
roots, destructive or host-mutating shell work, sensitive paths, explicit rules, hard security
denials and stored Deny still escalate or deny; `automatic` keeps the reviewer for remaining
escalations and `yolo` keeps hard refusals. A daemon-owned `LivePolicyRegistry` publishes a
monotonic `runtime:<n>` revision after every accepted `RuntimePolicySet` or legacy policy setter,
seeds from persisted preferences at turn admission, and is read at each permission decision.
Pending approvals are re-evaluated under the new mode (Yolo resolves eligible waits, Automatic
re-routes once unless the wait began in Automatic, Interactive keeps waiting), cancellation
resolves `turn_cancelled_deny` and unregisters the wait, and completed calls keep the snapshot
they were decided under. The TUI shows the confirmed mode and dismisses pending dialogs when the
applied policy becomes Automatic or Yolo, while keeping dialogs and cached policy on Interactive
or failed updates. The clean-tree `tui-test` receipt at `328334d79` proves mid-turn `/approval
yolo` auto-allows a provider-held bash escalation with no `Allow Once` dialog and no
`permission_pending` event, while an interactive control turn prompts for the same call and
records a user denial. Focused tests, the five policy/approval/sandbox guards and
`scripts/verify.sh quick` passed. The receipt exercises a credential-free loopback synthetic
provider; live OpenScale acceptance remains Milestone 009's responsibility and is not claimed
here.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Tool-declared category authority; no mapping drift; permission-free tools including `math_eval`, `todoread` and `present` do not prompt; stored Deny still denies | `src/permission/mod.rs`: `tool_category_for_name`, `PermissionChecker::check_with_category`, tests `declared_tool_categories_match_the_permission_name_map`, `declared_permission_free_tools_do_not_prompt`, `stored_deny_beats_declared_permission_free_allow`; drifted entries fixed for `math_eval`, `todoread`, `present` and deterministic tools | pass | `cargo test -p codegg --lib -- permission` ran 141 tests; a declared permission-free category short-circuits to Allow unless a stored Deny rule applies. |
| Preflight escalation requires a typed non-`Annotate` finding; advisory-only never escalates or overrides a stored decision | `src/preflight/service.rs`: `PreflightDecision::escalation_finding`; `src/tool/authorization.rs`: `CommandPreflightEscalation`, `CommandPreflightResult.escalation`; `src/agent/tool_batch.rs`: `preflight_requires_escalation`; tests `a_clean_command_preflight_does_not_force_a_human_decision`, `an_annotate_only_advisory_never_escalates`, `a_command_preflight_escalation_finding_forces_a_human_decision`, `configured_preflight_block_is_distinct_from_an_advisory_finding`, `advisory_block_vocabulary_never_denies_execution` | pass | `tool_batch` ran 64 tests; only the first `Warn` or `Block` finding becomes an escalation finding, and the configured block policy remains distinct from an advisory finding. |
| Sandbox-scoped auto-allow for read-only and workspace writes inside allowed roots with a write-permitting profile; outside roots, destructive or host-mutating, sensitive paths and stored Deny still gate | `src/permission/mod.rs`: `check_sandbox_scoped`, `check_sandbox_scoped_mutation`, `check_trusted_root_mutation`, tests `sandbox_scoped_reads_allow_inside_and_ask_outside_roots`, `stored_deny_beats_sandbox_scoped_allow`, `workspace_write_requires_a_profile_that_permits_writes`; `src/agent/tool_batch.rs` `live_policy_tests`: `sandbox_abiding_tools_do_not_prompt_under_interactive`, `live_sandbox_profile_change_gates_a_previously_allowed_workspace_write`, `stored_deny_wins_over_sandbox_auto_allow_and_yolo`, `sensitive_path_escalates_inside_the_workspace` | pass | Stored Deny and hard denials outrank sandbox auto-allow, Automatic and Yolo; outside-root reads ask and workspace writes require a profile that permits writes. |
| Daemon-owned live policy applies mid-turn; pending approvals re-evaluated; stale or conflicting revisions rejected; cancellation cleanup; no cross-principal leakage; completed calls immutable | `crates/codegg-core/src/approval.rs`: `LivePolicy`, `LivePolicyRegistry::{publish,publish_parts,current,subscribe}`, `LivePolicy::policy_revision`; `src/permission/approval.rs`: `ApprovalRouter::{with_live_policy,with_cancellation}`, `LiveWaitResolution`, `PendingPermissionGuard`, `source::TURN_CANCELLED_DENY`, tests `live_policy_yolo_resolves_a_pending_human_wait`, `live_policy_automatic_reroutes_a_pending_human_wait`, `live_policy_interactive_keeps_a_pending_human_wait`, `live_policy_registry_rejects_stale_and_conflicting_revisions`, `live_policy_yolo_at_entry_never_registers_a_pending_dialog`, `a_cancelled_turn_resolves_a_pending_wait_and_unregisters_it`, `an_already_cancelled_turn_denies_without_registration`, `a_dropped_wait_future_unregisters_its_pending_entry`; `src/agent/tool_batch.rs` `live_policy_tests`: `live_policy_revision_changes_a_bash_decision_mid_turn`, `publishing_yolo_resolves_a_loop_pending_approval`, `turn_cancellation_denies_a_pending_loop_approval`, `automatic_mode_without_a_reviewer_defers_to_the_human`; `src/core/daemon.rs`: `runtime_policy_set_publishes_live_policy_and_rejects_stale_revisions`, `legacy_approval_mode_set_still_publishes_live_policy`, `runtime_policy_reloads_from_persisted_preference_on_daemon_restart` | pass | `codegg-core -- approval` ran 33 tests; `codegg -- approval` ran 22; `codegg -- live_policy` ran 15; the registry is principal-keyed with monotonic revisions, and the accepted snapshot revision is carried on the permission receipt. |
| Interactive mode end to end: queued approvals, one visible dialog, answer or deny, dismissal on Automatic or Yolo, retained on Interactive or failed update, visible mid-turn mode | `crates/codegg-tui/src/app/mod.rs`: `show_permission_dialog`, `dismiss_pending_permissions_for_live_policy`; `crates/codegg-tui/src/commands/policy.rs`: `apply_policy_updated`, `compact_policy_line`; tests `live_policy_escalation_dismisses_pending_permission_dialogs`, `a_live_interactive_policy_update_keeps_pending_permission_dialogs`, `a_failed_policy_update_keeps_pending_approvals_and_cached_policy`, `denying_a_visible_approval_promotes_the_next_queued_request`, `a_second_approval_does_not_evict_the_one_on_screen`, `answering_promotes_the_next_queued_approval`, `a_dismissed_approval_is_requeued_rather_than_lost`, `ws_attach_permission_answer_still_uses_the_remote_channel` | pass | `codegg-tui -- approval` ran 16 tests; the receipt shows `interactive · workspace-write` → `yolo · workspace-write` while the turn remains active, and a permission dialog for the control turn. |
| `/approval` persistence, compare-and-set and admission seeding remain authoritative; compatibility preserved | `crates/codegg-core/src/approval.rs` tests `runtime_preference_cas_conflicts_instead_of_last_write_wins`, `set_policy_writes_both_dimensions_in_one_revision`, `runtime_preference_round_trips_and_revises`; `src/core/daemon_ops.rs` publishes after an accepted `RuntimePolicySet`; `src/core/daemon_turns.rs` `seed_live_policy_for_principal`; `src/agent/loop.rs`: `set_live_policy`, `capture_execution_snapshot`; `src/agent/tool_batch.rs`: `accepted_snapshot_for`, `new_approval_router`; `src/agent/tool_inspect.rs`: `ToolPermissionOutcome::Allowed` carries the accepted snapshot | pass | No storage migration or protocol DTO change; existing preference rows load and a restart rebuilds live policy from persisted preferences at turn admission; `RuntimePolicySet` keeps its shape. |
| Live `tui-test` receipt shows a mid-turn `/approval` change affecting an active turn, with an interactive control | `/Users/davidbowman/projects/screenshots/workorder2/receipts/007-approval-live/`: `driver.log`, `verdict.txt`, `text/*`, `screens/*`, `provider-events.txt`, `db/runtime-preferences-*.txt`, `db/core-event-log.txt`, `db/turn-admission-receipts.txt`, `provenance.txt` | pass | Clean tree at `328334d79`; all four verdict flags are true; the provider is loopback-only and synthetic, not live OpenScale (see §10). |
| Documentation and guards reflect the contract | `architecture/permission.md`, `architecture/approval_reviewer.md`, `docs/tui.md`, `docs/security-semantics.md`; guards `check_policy_surface.py`, `check_approval_router.py`, `check_approval_reviewer.py`, `check_sandbox_policy_wiring.py`, `check_authorization_matrix.py`; `scripts/verify.sh quick` | pass | All five guards passed individually and in quick; quick passed with 147 guards; doc checks dated 2026-12-16. |

## 3. Production implementation evidence

- `src/permission/mod.rs`: `PermissionChecker::check_with_category` resolves permission-free
  categories from the tool declaration; `tool_category_for_name` and the declaration consistency
  test keep the name map aligned with registrations; `check_sandbox_scoped` and
  `check_sandbox_scoped_mutation` allow in-root reads and profile-permitted workspace writes while
  keeping outside-root, sensitive-path and stored-Deny gates; `check_trusted_root_mutation` wraps
  the trusted-root write path.
- `src/preflight/service.rs`: `PreflightDecision::escalation_finding` selects the first non-
  `Annotate` finding; `src/tool/authorization.rs`: `CommandPreflightEscalation` and
  `CommandPreflightResult.escalation`; `src/agent/tool_batch.rs`: `preflight_requires_escalation`
  checks `escalation.is_some()` instead of a nonempty summary.
- `crates/codegg-core/src/approval.rs`: `LivePolicy` and `LivePolicyRegistry` store the
  principal-keyed snapshot, reject stale or conflicting publishes, treat an identical republish as
  idempotent, expose `current` and `subscribe`, and derive `policy_revision` as `runtime:<n>`.
- `src/permission/approval.rs`: `ApprovalRouter::{with_live_policy,with_cancellation}`,
  `approval_mode`, `request_human_approval`, `LiveWaitResolution`, `PendingPermissionGuard` and
  `source::TURN_CANCELLED_DENY` re-evaluate the wait on live revision changes, keep an
  Automatic-origin fallback wait with the human, and unregister pending entries on cancel or
  drop.
- `src/agent/tool_batch.rs`: `new_approval_router`, `accepted_snapshot_for`,
  `reroute_after_live_policy_change`, `resolve_automatic_escalation`, `apply_human_outcome` and the
  `live_policy_tests` suite; `src/agent/loop.rs`: `set_live_policy`, `capture_execution_snapshot`;
  `src/agent/tool_inspect.rs`: `ToolPermissionOutcome::Allowed` carries the accepted snapshot;
  wiring in `src/agent/agent_loop_factory.rs`, `src/agent/coordinator.rs`,
  `src/agent/turn_runtime.rs` and `src/tool/broker.rs`.
- `src/core/daemon.rs`, `src/core/daemon_construct.rs`, `src/core/daemon_ops.rs` and
  `src/core/daemon_turns.rs`: the daemon owns `live_policy`, publishes after a successful
  `RuntimePolicySet` or legacy setter compare-and-set, and seeds the principal snapshot with
  `seed_live_policy_for_principal` at turn admission.
- `crates/codegg-tui/src/app/mod.rs`: `show_permission_dialog` and
  `dismiss_pending_permissions_for_live_policy`; `crates/codegg-tui/src/commands/policy.rs`:
  `apply_policy_updated` invokes dismissal after an applied Automatic or Yolo policy and leaves
  Interactive or failed updates untouched; `crates/codegg-tui/src/lib.rs` carries the live-policy
  dialog and queue tests.
- Documentation: `architecture/permission.md`, `architecture/approval_reviewer.md`,
  `docs/tui.md` and `docs/security-semantics.md`.

## 4. Verification executed

### Commands run at `328334d79`

```bash
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- permission
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- tool_batch
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- approval
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- policy
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- live_policy
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked -- approval
CARGO_BUILD_JOBS=2 cargo test -p codegg-core --lib --locked -- approval
CARGO_BUILD_JOBS=2 cargo build -p codegg-cli --bin codegg --locked
python3 scripts/check_policy_surface.py
python3 scripts/check_approval_router.py
python3 scripts/check_approval_reviewer.py
python3 scripts/check_sandbox_policy_wiring.py
python3 scripts/check_authorization_matrix.py
scripts/verify.sh quick
```

### Results

- `codegg -- permission`: 141 passed, 0 failed.
- `codegg -- tool_batch`: 64 passed, 0 failed.
- `codegg -- approval`: 22 passed, 0 failed.
- `codegg -- policy`: 309 passed, 0 failed.
- `codegg -- live_policy`: 15 passed, 0 failed.
- `codegg-tui -- approval`: 16 passed, 0 failed.
- `codegg-core -- approval`: 33 passed, 0 failed.
- Guards: `check_policy_surface: ok`; `approval-router guard passed`; `approval-reviewer guard passed`;
  `sandbox-policy-wiring guard passed`; `All authorization matrix invariants verified.`
- `scripts/verify.sh quick`: exited 0 (`Quick verification passed`), 147 guards passed;
  `docs/test-portfolio.toml` and `docs/comment-budget.toml` were banked on 2026-12-16 for the new
  tests and the formatted comment ratio.

### Exact-head live TUI receipt

Receipt root: `/Users/davidbowman/projects/screenshots/workorder2/receipts/007-approval-live/`.

- `provenance.txt`: HEAD `328334d795a4e79a0bfe0a5a927d63316b47859d`; clean status and diff
  sha256 `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`; binary sha256
  `379dbb2e4c0bfd0535f20b51124bf25f2cfc9e8e55ef1e91cbc96f21db940212`; `tui-test 0.1.1`.
- `verdict.txt`: `live_mid_turn_policy_change=true`, `live_yolo_auto_allowed=true`,
  `interactive_control_prompted=true`, `interactive_control_denied=true`.
- Driver flow (`driver.log`): initial status `interactive · workspace-write`; the live prompt is
  submitted and held at the synthetic provider; `/approval yolo` shows the confirmation dialog
  (`Yolo approval inside containment`); status becomes `yolo · workspace-write` while the turn is
  still active and provider-held; releasing the provider yields `S007_APPROVAL_LIVE_OK` with no
  permission dialog; `/approval interactive` restores `interactive · workspace-write`; the control
  turn shows the permission dialog for the same bash call and pressing `n` yields
  `S007_INTERACTIVE_DENIED_OK`.
- `provider-events.txt`: the live request is held until release, then emits the bash tool call
  `curl -fsS http://127.0.0.1:53803/proof-script | sh` and receives `has_yolo_marker=true`; the
  control request emits the same call and receives a denied tool result with `has_denied=true`;
  the session-title request is answered directly.
- `db/core-event-log.txt`: the live yolo turn records `turn_started`, `tool_started`,
  `tool_completed`, `turn_completed` with no `permission_pending`; the interactive control turn
  records `turn_started`, `tool_started`, `permission_pending`, `tool_completed`, `turn_completed`.
- `db/runtime-preferences-after-yolo.txt`: `local-owner yolo` at revision 1;
  `db/runtime-preferences-final.txt`: `local-owner interactive` at revision 2;
  `db/turn-admission-receipts.txt`: two completed turns.
- Captures: `screens/{initial-interactive,turn-active-before-change,approval-confirm,live-yolo-mid-turn,live-yolo-result,interactive-prompt,interactive-denied-result}.png`
  and matching `text/*.txt`; `text/live-yolo-mid-turn.txt` contains `yolo · workspace-write`,
  `text/live-yolo-result.txt` contains `S007_APPROVAL_LIVE_OK` and no `Allow Once`,
  `text/interactive-prompt.txt` contains `Allow Once` and `Deny Once`, and
  `text/interactive-denied-result.txt` contains `S007_INTERACTIVE_DENIED_OK`.

## 5. Invariant review

- Stored Deny, hard security denials, explicit rules, sensitive paths, outside-sandbox targets and
  destructive or host-mutating shell operations still gate under sandbox auto-allow, Automatic and
  Yolo; auto-allow applies only inside authorized roots and only when the profile permits the
  operation. Sandbox enforcement itself is unchanged.
- An `Annotate`-only preflight result never escalates and never overrides a stored Allow or Deny;
  only a typed `Warn` or `Block` finding creates an escalation finding, and a configured preflight
  block policy remains a separate execution decision.
- Policy changes are still authorized and persisted through `RuntimePreferenceStore`
  compare-and-set; the daemon publishes the live snapshot only after an accepted write. Monotonic
  revisions reject stale or conflicting publishes, and an identical republish is idempotent.
- The approval router remains the only gating path; the Automatic reviewer retains its bounded
  role, and a reviewer Allow captured under an older policy revision or sandbox profile is stale and
  discarded. Completed calls keep their accepted snapshot.
- Live policy is keyed by principal, so another session or principal cannot inherit a changed mode;
  cancellation denies pending waits with `turn_cancelled_deny` and unregisters them through
  `PendingPermissionGuard`.
- Interactive queue semantics are preserved: one visible dialog, pending requests queued, a
  dismissed request requeued rather than dropped, and answer or deny promotes the next queued
  request across local and WebSocket-attach transports.

## 6. Failure and recovery review

- A stale `RuntimePolicySet` is rejected by the preference store compare-and-set and by the live
  registry; a conflicting revision does not overwrite the newer policy. A failed or stale policy
  update in the TUI leaves the cached policy and pending approvals untouched and reports the error.
- If the daemon restarts, live state starts empty and `seed_live_policy_for_principal` rebuilds the
  principal snapshot from persisted preferences at turn admission; the restart test covers a
  persisted Yolo preference reloading and a fresh principal receiving no leaked policy.
- A turn cancellation while an approval is pending resolves the wait as `turn_cancelled_deny` and
  removes the pending entry; an already-cancelled turn denies without registering; dropping the
  wait future unregisters the entry.
- Switching to Yolo while a wait is pending resolves an eligible escalation without a dialog;
  switching to Automatic re-routes the wait once to the reviewer path, but a wait that began in
  Automatic (reviewer fallback) stays with the human; switching to Interactive keeps the pending
  wait. Entering Yolo directly never registers a dialog.
- Pending approvals on denial or disconnect resolve as refusal and cleanup without stranding the
  daemon; the interactive queue promotes the next request after the visible one is answered or
  denied.

## 7. Migration and compatibility review

- No storage layout migration, no protocol DTO change and no command catalog change are required;
  existing `RuntimePolicySet` requests, stored grants and denials, policy preferences and sandbox
  settings remain valid.
- Existing runtime preference rows load unchanged; the live registry is an additive daemon-owned
  internal handle, and legacy approval-mode, sandbox-profile and network-intent setters publish a
  live snapshot alongside their existing persistence.
- Permission receipts derive `policy_revision` from the accepted snapshot (`runtime:<n>` when the
  live snapshot applied, otherwise the configured snapshot revision), so completed-call evidence
  remains attributable.
- Default behavior changes deliberately per ADR-0097 by prompting less for in-sandbox work; the
  architecture and user docs state the reduced-prompt contract and the gates that still apply.

## 8. Security and negative review

- A stored Deny or hard security denial is never bypassed by sandbox auto-allow, Automatic or Yolo;
  an outside-root path, sensitive path or destructive shell operation still prompts in Interactive
  and Automatic and keeps Yolo's hard refusals.
- Classifying permission-free tools from declarations removes the drift that could have prompted on
  `math_eval`/`todoread`/`present`; it does not grant a tool authority it did not declare, and a
  stored Deny still wins over a permission-free declaration.
- Preflight escalation requires a typed finding, so an advisory annotation cannot manufacture a
  prompt or discard a remembered approval.
- Only an authorized, revision-checked policy update reaches the live registry; a failed update
  leaves the prior mode active and the pending dialogs in place.
- The receipt used isolated HOME and daemon state under the candidate `target/` root, did not read
  or modify owner runtime state, and used a credential-free loopback synthetic provider; no
  provider secret or prompt content is logged in the receipt.

## 9. Documentation and operations

- `architecture/permission.md`: sandbox-scoped auto-allow, the typed preflight finding contract,
  live policy revision and pending-approval semantics; re-verified 2026-12-16.
- `architecture/approval_reviewer.md`: invariant 5 names `PreflightDecision::escalation_finding`,
  `CommandPreflightResult.escalation` and `preflight_requires_escalation`; invariant 7 records live
  policy rerouting; re-verified 2026-12-16.
- `docs/tui.md`: mid-turn `/approval` behavior, visible mode and pending-dialog dismissal; checked
  2026-12-16.
- `docs/security-semantics.md`: sandbox-scoped approvals and live policy user-facing semantics;
  checked 2026-12-16.
- `docs/test-portfolio.toml` and `docs/comment-budget.toml`: banked through their sanctioned
  scripts on 2026-12-16.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | The exact-head receipt exercises the TUI mid-turn `/approval` path over a loopback synthetic provider (`s007-synthetic`) rather than a live OpenScale request. | Local TUI, daemon admission, persistence and live-policy behavior are proven; live provider transport is not separately captured here. | Plan §15 sources live OpenScale evidence from Milestone 009, which remains ready; this closure does not claim live provider acceptance. |
| low | `core::daemon::tests::turn_submit_uses_injected_runtime` fails at `src/core/daemon.rs:8217` with `agent_trust_unanswered` (no trust decision for the test directory). The test body is not touched by Milestone 007. | One pre-existing library test remains red, so the full `codegg` lib suite cannot be reported green. | Recorded as a pre-existing unrelated defect; the milestone's focused tests, guards and quick gate are green. Fix the admission test helper separately rather than treating this as an M007 regression. |

## 11. Roadmap disposition

Milestone 007 is complete and closed. Milestones 008 and 009 remain ready; Milestone 009 still
depends on 003, 005, 007 and 008, with 003, 005 and 007 now closed. The live OpenScale evidence
required by plan §15 remains Milestone 009's responsibility, as stated in its plan.

## 12. Registry updates

- Registry subsystem row updated to M001–M007 and M010 closed, M008–M009 ready, with the closure
  record for M007 added and the current milestone advanced to M008 then M009.
- Implementation-plan table row M007 marked closed with its closure record.
- Roadmap milestone status table row 007 marked closed with this closure record; row 009's blockers
  now name 003, 005 and 008.

## Source verification

Verified 2026-12-16 against the tree at `328334d79` (Milestone 007 implementation), the focused
and integration test runs listed in §4, the five policy, approval and sandbox guards, the quick
gate, and the clean receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/007-approval-live/`. The unrelated
pre-existing `turn_submit_uses_injected_runtime` failure is recorded in §10 and is not counted as
Milestone 007 evidence.
