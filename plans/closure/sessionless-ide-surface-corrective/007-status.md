# Sessionless IDE surface corrective Milestone S007 — Closure Status

Status: not closed — acceptance blocked on open gates

This is the §15 status file with the actual outcome of the 2026-12-14 review. It is not an acceptance
or closure claim: S007 remains active, S002 remains unclosed, and no closure is asserted here.

Source implementation plan:

- `plans/implementation/sessionless-ide-surface-corrective/007-a-project-tab-is-not-a-permission.md`

Acceptance follow-up:

- `plans/implementation/sessionless-ide-surface-corrective/007-acceptance-follow-up.md`

Source subsystem roadmap:

- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` §2 (I3), §7, §12

Authorizing decisions:

- `plans/adrs/ADR-0085-actions-bind-a-session-on-demand.md` (accepted)
- `plans/adrs/ADR-0086-project-agent-trust-is-a-directory-grant.md` (accepted)

Repository baseline reviewed: `8e8af4aa3386c2f474d68e30128d02c56a3aeab0` on
`feat/auto-20261128-eff72923`, plus a mixed, uncommitted worktree (more than 160 dirty entries;
106 tracked files changed at review). The committed HEAD does not contain the S007 implementation.

Receipt id: `s007-live-r2`, package
`plans/closure/sessionless-ide-surface-corrective/receipts/s007-live-r2/` (provenance, raw frames,
manifests, collection records, verification logs and `README.md`).

Reconciliation candidate: branch `work/s007-reviewable-candidate-20261214` at
`/Users/davidbowman/projects/codegg/.worktrees/s007cand`, based on
`8e8af4aa3386c2f474d68e30128d02c56a3aeab0`. It carries the S007 implementation plus its
explicitly labeled observer lifecycle/read-only support and the S007 receipts/evidence; it excludes
the S006 rerun/test-history/shell/goals/share and refusal-manifest work, config-declared-languages
M001–M003 (LSP/config) work, unrelated situational-bar UI polish, and the mixed-tree lsp-ide skill
trim and broad comment-budget rebaseline. The mixed worktree remains untouched. On 2026-12-14 the
owner authorized sanctioned manifest writers; the candidate working tree (uncommitted on top of
`cac168cd7`) now carries the toast guard's `--write --decisions FILE` writer, the reconciled
`docs/toast-disposition.toml`, and matching toast policy docs. S006's refusal-manifest interface
stays outside this candidate; its committed fragment refusal guard passes. S007 is still **not
closed**: the candidate manifest port is uncommitted and not re-attested, independent acceptance
has not been re-run, the S006 refusal-manifest interface and rerun/session-residue decision remain
open, and `s007-live-r2` receipts were captured from the mixed-tree binary `023d0ca6…`, not the
candidate build.

Candidate verification (2026-12-14): `cargo check -p codegg-tui --lib --locked`,
`cargo check -p codegg --features server --lib --locked`, `--no-run` builds for `tui_render` and
`server_feature`, and `cargo fmt --all -- --check` pass. Focused library tests pass: composer 133,
seam 9, presence 10, observe 38, workspace_dashboard 82, prompt 129, task 107, observer 23,
tabless_workspace_observe 1, socket_direct_projection_unsubscribe 1, socket_nested_observe 1.
Render tests pass: `workspace_s007_identity_repair` 1 and `observer_` 9. Guard self-tests pass.
After the 2026-12-14 toast-manifest port on the candidate working tree:
`check_toast_disposition.py --self-test` passes (14 cases), its sanctioned writer reconciled
`docs/toast-disposition.toml`, the live guard passes (555 observed, 645 entries), and
`scripts/verify.sh quick` exits 0 (148 guards passed, 0 failed; log
`target/verify-quick-post-manifest.log`). The committed refusal guard passes because the candidate
excludes the S006 manifest interface. Skill, comment-budget, test-portfolio (banked at 19333),
doc-budget, planning, legibility, and test-ownership guards pass.

Independent review: verifier subagent report of 2026-12-14 — verdict **FAIL (acceptance / closure)**;
no confirmed high or medium product correctness or security defect in the inspected S007 paths.

## 1. Executive finding

The S007 product behaviour is implemented and credibly receipted on the current tree. The retired
literal `No active project tab` and the variant `SessionCreateRefusal::ProjectTabUnavailable` are gone
from production TUI source. A missing project tab is materialized from project/workspace data rather
than refused; capacity and absent project/workspace remain honest data refusals. The isolated
`s007-live-r2` package independently shows a never-seen launch, a tab-less selected project, a prompt
turn that opens its tab and receives a reply, read-only observation of the intended session, and a
task sheet that opens, cancels and schedules nothing.

S007 cannot be accepted or closed yet. The original review found §13 criterion 5 failing:

- At the reviewed commit `cac168cd7` and mixed tree, `scripts/verify.sh quick` was red at
  **146 guards passed, 2 failed**: `scripts/check_no_session_named_refusals.py` (31 problems) and
  `scripts/check_toast_disposition.py` (35 problems). That report is historical: on 2026-12-14 the
  owner authorized sanctioned manifest writers. The candidate working tree now carries the toast
  writer and reconciled manifest, its toast guard passes, and `scripts/verify.sh quick` exits 0
  (148 guards passed, 0 failed). The mixed worktree remains mixed; the candidate port is
  uncommitted, and the S006 refusal-manifest interface is still outside the candidate.
- The original mixed worktree shared unrelated M001/M002/M003/S006/LSP/config/desktop work with
  S007; the isolated candidate branch separates S007, but re-attestation and independent acceptance
  remain open.

The missing closure record problem is addressed only as this honest status record; a closure record
claiming completion is not written.

## 2. Acceptance criteria (§13)

| # | Criterion | Evidence inspected | Result |
|---|---|---|---|
| 1 | `grep -rn "No active project tab" crates/codegg-tui/src` has no production hit | source grep: no matches in `crates/codegg-tui/src`; remaining hits are historical plan/closure text and disposition-manifest message records | met |
| 2 | `SessionCreateRefusal::ProjectTabUnavailable` does not exist | repo grep: only historical plan/closure references; `commands/session_seam.rs::SessionCreateRefusal` has `CoreClientUnavailable`, `ProjectContextUnavailable(String)`, `CommandChannelUnavailable` | met |
| 3 | Fresh launch in a never-seen directory, Workspace view, select a project with no tab, type a prompt: tab opens and turn starts, proved by a tui-test frame | `fresh/` (trust box over painted IDE, workspace binding, trust row) plus `prompt/before.png|txt`, `prompt/after.png|txt`, `before/after-tab-manifest.json`, `after-manifest-collection.txt`, provider reply and new session row | met |
| 4 | `/observe` and the task sheet act in the same state | `observe/before|after.png|txt`, manifests and collections show target absent then materialized, `OBSERVED SESSION · READ-ONLY` for the seed session, no new session; `task/before|task-mode|after|after-cancel.png|txt`, manifests, `schedule-count.txt=0`, no new session | met |
| 5 | `scripts/verify.sh quick` green; only intended uncommitted paths | 2026-12-14 candidate working-tree rerun: `scripts/verify.sh quick` exits 0 at 148/0 with workspace type-check passed (log `target/verify-quick-post-manifest.log`); candidate toast guard passes via the sanctioned writer on reconciled manifest (555 observed, 645 entries). `verification/verify-quick.log` (red 146/2, 31 + 35 problems, mixed tree) remains historical. The candidate port is uncommitted and not re-attested; S006 refusal-manifest interface is outside the candidate. | **partially met — candidate quick green; re-attestation/S006 interface unmet** |

## 3. Requirement-to-evidence matrix (§§6–12, §15)

| Requirement | Evidence | Result |
|---|---|---|
| §6 resolver order, capacity, no-project, no-workspace, never close tabs | `commands/workspace_dashboard.rs`: `resolve_composer_target`, `begin_composer_target_resolution`, `ComposerRefusal::{NoProject, TabCapacity, WorkspaceUnavailable, ResolutionInProgress}`, `find_workspace_target_tab`, `selected_workspace_target`; resolver tests in `commands::workspace_dashboard::tests` (84 passed) cover existing tab, selected workspace, ambiguity, capacity, no project, no workspace, last-tab fallback, stale/reconnect/cancel | met |
| §6 seam: resolver in capture path; variant deleted | `commands/session_seam.rs::with_session`, `start_pending_session_create`, `has_bound_session`; deferred `SessionCreate` waits for target materialization and validates live context/tab; 9 seam tests passed including `selected_workspace_action_replaces_mismatched_bound_session_with_target_session` and `runs_immediately_when_a_session_matches_the_active_tab` | met |
| §6 prompt: resolve before route token | `app/prompt_turn.rs::{send_prompt_with_target, session_matches_target}`; Workspace selection resolves/pends before capture; session reuse requires exact tab/project/workspace/session identity; `NoProject` is the only project refusal; 127 prompt tests passed including `prompt_for_workspace_b_does_not_reuse_workspace_a_session`, `supplied_prompt_target_must_match_the_live_active_tab`, `stale_route_completion_cannot_bind_or_submit` | met |
| §6 task: typed `capture_route` and callers | `commands/work_orders.rs::capture_route` returns `Result<UiRouteToken, ComposerRefusal>`; mounted `TaskView`/`TaskSchedule` route by captured project/workspace, materialize via `ProjectGet` (`PendingTaskViewProjectResolution` / `PendingTaskScheduleProjectResolution`, `apply_task_project_materialized` / `apply_task_schedule_project_materialized`), cancel stale selections, report capacity; 110 task tests passed including `mounted_task_view_captures_captured_workspace_tab_while_another_workspace_tab_is_active`, `schedule_confirmation_materializes_captured_workspace_and_submits_captured_route`, `schedule_confirmation_at_capacity_reports_refusal_without_opening_or_closing_tabs`, `closing_schedule_sheet_cancels_pending_materialization_and_late_apply_opens_no_tab` | met |
| §6 presence, observe, session switch | `commands/presence.rs::show_collaborators`/`refresh_collaborators`, `commands/observe.rs::dispatch_observe`, `commands/sessions.rs::start_activate_session` use `begin_composer_target_resolution`; command intent tests in `workspace_dashboard`: `collaborator_actions_resume_once_for_the_materialized_project`, `observe_resumes_against_the_materialized_project`, `session_switch_resumes_on_a_tab_for_the_composer_project`; observe filter 38 passed; presence filter 10 passed | met |
| §6/§10 manifest project entries and guard fixtures | 2026-12-14 candidate update: `scripts/check_toast_disposition.py --self-test` and live guard pass; the sanctioned writer reconciled `docs/toast-disposition.toml` (555 observed, 645 entries) from reviewed decisions. The candidate excludes the S006 refusal manifest and its committed fragment guard passes; the manifest-backed refusal interface is still absent from the candidate. | **partial — toast met; S006 refusal interface unmet** |
| §7 WP-A–F / §10 tests | resolver outcomes, seam, prompt, task, presence/observe/session-switch, stale/capacity/no-project tests present and selected by §11 filters; independent rerun: composer 133, seam 9, task 110, observe 38; workspace_dashboard 84, prompt 127, presence 10, plus guard self-tests | met |
| §8 failure, cancellation, restart, capacity, no-workspace | stale route/generation/selection completions drop; cancellation consumes pending intents; capacity checked before opening and never closes tabs; resolver activates existing tab first; `app/state/execution_context.rs::resolve_active` now reports `No project is selected; choose a project first.` with a test asserting no tab wording | met |
| §9 compatibility and migration | S007 paths are frontend resolution only; no S007 wire, storage or config migration. (Unrelated dirty tree changes are outside S007 and are not attributed to it.) | met for S007 paths |
| §11 commands | `composer`, `seam`, `task`, `observe` passed; guard self-tests passed; 2026-12-14 candidate rerun: toast live guard passes, committed refusal guard passes, and `verify.sh quick` exits 0 at 148/0 with workspace type-check passed (log `target/verify-quick-post-manifest.log`); the prior red `s007-live-r2` logs remain historical. `verify.sh full` was not run. | partial — candidate quick green; re-attestation/S006 interface pending |
| §12 documentation | `architecture/tui.md` (S007 contract, no stale `ProjectTabUnavailable`, source verification) and `.opencode/skills/tui/SKILL.md` updated together; S007 plan, follow-up, addendum and registry point to the open gates | met |
| §15 closure evidence | resolver/tests, isolated receipts, guard fixtures present; this status record records the failed acceptance outcome and blockers | met as status; closure not claimed |

Additional trace from independent review: the only `.ok()` on `capture_route` is
`commands/work_orders.rs::persist_task_model_best_effort`. It runs only from
`apply_task_create_success` after a successful `WorkOrderCreate`, when the captured target tab
already exists; the optional route only names the background scope for a best-effort preference save.
It does not gate the task action or any user mutation, and any save failure is surfaced by
`apply_task_model_pref_saved`. No reachable user-visible refusal is swallowed there.

## 4. Live receipt provenance (`s007-live-r2`)

- Candidate binary: `target/debug/codegg`, SHA-256
  `023d0ca6141119d67a82b6e1403cb79a8f44d69c1b5df8895a389691624f7656`, size 522,339,376,
  built with `cargo build --locked -p codegg-cli --bin codegg`. Exact run tree, binary mtime,
  build time and dirty-tree hashes are in `provenance.txt`. A test-only fixture edit in
  `crates/codegg-tui/src/app/turn_submit.rs` happened before the final rebuild and receipt rerun;
  the rebuilt binary content is identical (same SHA-256).
- Isolation: per-surface `HOME`, `CODEGG_DAEMON_HOME` and workspaces under `target/s7r/`,
  `tui-test` home `target/t/`; no owner catalog, trust or `~/.codegg` access. Provider is a
  synthetic loopback OpenAI-compatible mock on `127.0.0.1`, model `openai/s007-synthetic`, dummy
  token, serving only `S007_SEED_REPLY`; request log contains only `GET /v1/models` and
  `POST /v1/chat/completions`.
- Fresh: never-seen directory shows the trust box while the IDE paints; permitting trust reaches
  `Ask anything`, and Workspace view lists `fresh-project`; DB rows show trust `allowed` and
  workspace binding source `tui-launch`.
- Prompt / observe / task: each surface uses a fresh seed home/daemon and target workspace; a seed
  turn establishes the target project/workspace and seed session, then the action TUI launches in an
  anchor workspace with a separate fresh action HOME and the same daemon. Because the initial clean
  launch does not schedule a manifest write, the anchor-only tab snapshot is flushed by exiting a
  bootstrap action TUI through two `Ctrl+C` presses (`prepare_shutdown`), then restored by a second
  action TUI in the same action HOME; this transition is documented in `action-setup-note.txt` and
  `manifest-bootstrap-collection.txt`. The action TUI's live PID, manifest mtime ≥ launch marker,
  F12 text-stability check (1 attempt each in this run) and copy hash are recorded for every capture.
  No visible tab strip exists in this TUI build; the live-client manifest is the tab evidence.
- What each surface proves: prompt submits `S007_PROMPT_NO_TAB_ACTION`, materializes the target tab
  with a new session `f264bfe9-8ba0-4dcf-ae95-c1319d6263a7` (seed
  `c7cb4b4c-7782-449d-bda3-d4b247c433a6`), and receives `S007_SEED_REPLY`;
  observe materializes the target tab and shows `OBSERVED SESSION · READ-ONLY` for seed session
  `3c487566-d776-4203-acd7-4285505bd975` with no new session; task opens the `Schedule Task` sheet
  for target-task with the draft and synthetic model, and Esc cancels it with `schedule-count=0`
  and no new session. Anchor tabs are preserved in all after-manifests and trust is unchanged.
- Not claimed: this package does not prove a task mutation (opening and cancelling a sheet proves
  opening/cancellation only), does not claim observer live forwarding of a distinct post-subscription
  turn (prior baseline observer frames exist separately), and does not prove capacity refusal live
  (covered by unit tests). No visible tab strip exists.
- Independent review notes carried forward: the bootstrap graceful-shutdown/relaunch means the
  before-state is a restored live state in a second process rather than continuous first launch; the
  live PID/mtime/F12 binding and documented seed-to-action transition keep it acceptable for this
  evidence, and this caveat is recorded here. Process listings in the final run are filtered to the
  run's `target/s7r` runtime root so unrelated pre-existing daemons are not included.

## 5. Guard and interface gate (updated 2026-12-14)

The original review recorded a red gate at the reviewed commit/mixed tree: refusal guard 31
problems (107 observed, 116 recorded), toast guard 35 problems (540 observed, 623 recorded), and
`scripts/verify.sh quick` red at 146/2. That report is historical.

On 2026-12-14 the owner answered the manifest-policy questionnaire ("Authorize a sanctioned manifest
writer to update both disposition manifests to match current source"). Mixed-tree both writers and
manifests were reconciled; the candidate worktree's scope excludes S006's refusal-manifest work.
The candidate working tree (uncommitted on top of `cac168cd7`) carries:

- `scripts/check_toast_disposition.py --write --decisions target/manifest-decisions-toast.json`,
  with reviewed JSON decisions generated from the candidate's own observed drift.
- Writer summary `5 updated, 23 added, 7 stale dropped`; `docs/toast-disposition.toml` reconciled to
  `555 site(s) across 55 file(s), 645 entr(ies)`.
- `python3 scripts/check_toast_disposition.py --self-test` → pass (14 cases).
- `python3 scripts/check_toast_disposition.py` → pass (`ok: 555 site(s) across 55 file(s), 645
  entr(ies)`).
- `python3 scripts/check_no_session_named_refusals.py` (committed fragment guard) → pass (`no
  session-named refusal in production source`); the candidate does not carry S006's manifest-backed
  refusal guard or `docs/refusal-disposition.toml`.
- `scripts/verify.sh quick` → exit 0: **148 guards passed, 0 failed**; workspace type-check passed
  (log `target/verify-quick-post-manifest.log`).

No manifest was hand-edited, no guard was weakened, and no policy was inferred. The S006
refusal-manifest interface is still not present in the candidate and remains an acceptance gate;
S006's separate rerun/session-residue disposition remains open.

## 6. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| high | Candidate toast-manifest port is uncommitted on top of `cac168cd7`; candidate not re-attested; S006 refusal-manifest interface is outside the candidate | Candidate review/commit identity and the S006 interface gate are not final; closure cannot claim acceptance | Commit only when the owner asks; re-attest binary/diff identity and rerun the §11 checks; carry the authorized S006 refusal-manifest interface separately and keep its rerun/session-residue decision open |
| medium | Mixed worktree remains mixed (>160 dirty entries); isolated candidate is the reviewable path but the port is uncommitted | Mixed tree is not "only intended paths"; candidate needs commit/re-attestation before review | Keep the mixed tree untouched; use the isolated candidate for re-review after commit/re-attestation |
| medium | Independent acceptance verdict is FAIL from the prior review; no re-acceptance has run on the candidate port | S007 remains active; S002 remains unclosed | Re-run independent acceptance on the final reviewable candidate after commit/re-attestation |
| low | Bootstrap relaunch weakens before-state continuity | Before-state is a restored live state; documented and bound by PID/mtime/F12 | Keep the caveat in acceptance review; no product change required |
| low | Manifest mtime has 1-second granularity (1s margin over launch marker) | Mitigated by live PID, F12 text hash and copy hash; no observed ambiguity | No action required; drive collection method remains explicit |
| low | No live post-subscription observer forwarding turn or task mutation in this package | Not claimed by this package; opening/cancelling proves sheet opening only | Optional supplementary receipt if a future acceptance scope requires live forwarding or mutation; not a substitute for the S007 criteria |
| info | `.ok()` on `capture_route` at `persist_task_model_best_effort` | Traced to a post-creation best-effort preference scope, not a user-action refusal | None required |

No high or medium product correctness/security defect was confirmed in the inspected S007 paths.
Workspace A/B identity is explicit, cross-workspace session reuse is refused, stale completions
drop, capacity never closes tabs, observer remains read-only with cleanup tests passing, trust is
untouched by S007 paths, and S007 adds no wire/storage/config migration.

## 7. Roadmap disposition

S007 stays **active — acceptance open**; it is not closed. This status record records the review
outcome, the 2026-12-14 candidate toast-manifest port and the remaining candidate/S006 gates. S002
stays unclosed and is not unblocked by this record; no S002 closure record is written. S006 stays
separate and open; the candidate excludes its refusal-manifest interface and the S006
rerun/session-residue disposition is not silently decided here. No other milestone status changes.

## 8. Registry and roadmap updates

`plans/registry.md` and `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` name this
status record, the `s007-live-r2` receipts, the candidate toast-manifest port and the remaining
gates while keeping S007 active. `plans/implementation/sessionless-ide-surface-corrective/007-a-project-tab-is-not-a-permission.md`
and its acceptance follow-up point at the same evidence and gates.

## Source verification

Verified 2026-12-14 against `8e8af4aa3386c2f474d68e30128d02c56a3aeab0` plus the dirty worktree:
`crates/codegg-tui/src/commands/workspace_dashboard.rs::{resolve_composer_target,
begin_composer_target_resolution, ComposerRefusal}`,
`crates/codegg-tui/src/commands/session_seam.rs::SessionCreateRefusal`,
`crates/codegg-tui/src/app/prompt_turn.rs::session_matches_target`,
`crates/codegg-tui/src/commands/work_orders.rs::{capture_route, persist_task_model_best_effort}`,
`crates/codegg-tui/src/app/state/execution_context.rs::resolve_active`,
`architecture/tui.md`, `.opencode/skills/tui/SKILL.md`, the `s007-live-r2` provenance/frames/
manifests/verification logs, the live guard outputs and self-tests, `scripts/verify.sh quick`
log, and the verifier report. Re-verify symbols before relying on any line number or dirty-tree
hash; the receipt package's `provenance.txt` is authoritative for its own run.

Re-verified 2026-12-14 on candidate branch `work/s007-reviewable-candidate-20261214`: the toast
writer's `--write --decisions FILE` path and 14-case self-test, written
`docs/toast-disposition.toml` (555 observed, 645 entries), committed fragment refusal guard, and
`scripts/verify.sh quick` exit 0 (148/0; log `target/verify-quick-post-manifest.log`). Candidate
changes remain uncommitted; S007 remains active and not closed.
