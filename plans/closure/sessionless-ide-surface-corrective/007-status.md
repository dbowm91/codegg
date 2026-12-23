# Sessionless IDE surface corrective Milestone S007 — Closure Status

Status: closed 2026-12-15 — independent re-acceptance PASS on candidate HEAD `a7c1204cf` with `s007-live-r4` receipts; S006 and S002 closed the same day

This is the §15 status file. It began as the record of the 2026-12-14 review, which found S007 not
acceptable on open gates; it now records the 2026-12-15 closure after independent re-acceptance
PASS. The earlier review history is kept below; the "Closure update (2026-12-15)" section
supersedes every "not closed" statement in the historical sections.

Source implementation plan:

- `plans/implementation/sessionless-ide-surface-corrective/007-a-project-tab-is-not-a-permission.md`

Acceptance follow-up:

- `plans/implementation/sessionless-ide-surface-corrective/007-acceptance-follow-up.md`

Source subsystem roadmap:

- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` §2 (I3), §7, §12

Authorizing decisions:

- `plans/adrs/ADR-0085-actions-bind-a-session-on-demand.md` (accepted)
- `plans/adrs/ADR-0086-project-agent-trust-is-a-directory-grant.md` (accepted)

Historical review baseline: `8e8af4aa3386c2f474d68e30128d02c56a3aeab0` on
`feat/auto-20261128-eff72923`, plus a mixed, uncommitted worktree (more than 160 dirty entries;
106 tracked files changed at review). The committed baseline HEAD did not contain the S007
implementation.

Receipt ids: `s007-live-r3`, package
`plans/closure/sessionless-ide-surface-corrective/receipts/s007-live-r3/` (candidate-bound: branch
`work/s007-reviewable-candidate-20261214`, HEAD
`c0ddcfa9b0499f891f05bbe4d2b3952eb763c744`, clean tracked tree, binary SHA-256
`2f347d0a0d22e0e9f794921b5dc41f3ffbf112575a463f901951aa4c4882d872`), supersedes `s007-live-r2`
as candidate-bound evidence. `s007-live-r2`
(`plans/closure/sessionless-ide-surface-corrective/receipts/s007-live-r2/`) remains the
historical mixed-tree package (binary `023d0ca6…`) and was not edited.

Reconciliation candidate: branch `work/s007-reviewable-candidate-20261214` at
`/Users/davidbowman/projects/codegg/.worktrees/s007cand`, based on
`8e8af4aa3386c2f474d68e30128d02c56a3aeab0`. It carries the S007 implementation plus its
explicitly labeled observer lifecycle/read-only support and the S007 receipts/evidence; it excludes
the S006 rerun/test-history/shell/goals/share and refusal-manifest work, config-declared-languages
M001–M003 (LSP/config) work, unrelated situational-bar UI polish, and the mixed-tree lsp-ide skill
trim and broad comment-budget rebaseline. The mixed worktree remains untouched. On 2026-12-14 the
owner authorized sanctioned manifest writers; the candidate commits the toast guard's
`--write --decisions FILE` writer, the reconciled `docs/toast-disposition.toml`, and matching
toast policy docs in `c0ddcfa9b` on top of `cac168cd7`. On 2026-12-14 the owner also answered
the temporary Action-session residue question with "Retain and report it" and instructed
"Accept ADR-0093; proceed": ADR-0093 is accepted, S006 is active for implementation on this
isolated candidate, and its refusal-manifest interface and S006 code are being implemented. S007
is still **not closed**: the S006 refusal-manifest interface remains an acceptance gate, and
independent acceptance on the candidate remains outstanding after that interface lands.

Candidate verification (2026-12-14, committed candidate `c0ddcfa9b`): `cargo check -p codegg-tui
--lib --locked`, `cargo check -p codegg --features server --lib --locked`, `--no-run` builds for
`tui_render` and `server_feature`, and `cargo fmt --all -- --check` pass. Candidate-bound
`s007-live-r3/verification/` logs record focused library tests passing: composer 133, seam 9,
task 107, observe 38, workspace_dashboard 82, prompt 129, presence 10. Guard logs on the committed
candidate: `check_toast_disposition.py --self-test` passes (14 cases), its live guard passes
(555 observed across 55 files, 645 entries), and the committed fragment refusal guard's self-test
and live guard pass. `scripts/verify.sh quick` exits 0 (148 guards passed, 0 failed in 83.8s;
log `plans/closure/sessionless-ide-surface-corrective/receipts/s007-live-r3/verification/verify-quick.log`).
Skill, comment-budget, test-portfolio (banked at 19333), doc-budget, planning, legibility, and
test-ownership guards pass.

Independent review: prior verifier subagent report of 2026-12-14 — verdict **FAIL (acceptance /
closure)**; no confirmed high or medium product correctness or security defect in the inspected
S007 paths. Independent re-acceptance on committed candidate `c0ddcfa9b` plus `s007-live-r3`
(receipt HEAD `fcf322a27`) on 2026-12-14 — verdict **FAIL (acceptance/closure)** solely on the
then-unmet S006 refusal-manifest interface dependency and the then-open S006
rerun/session-residue owner decision; §13 items 1–4 and the §11 logs match, the candidate tree is clean, and no confirmed
high/medium product defect was found. Low note: `r3/verification/verify-quick.log` predates the
plans-only receipt commit `fcf322a27`; the source commit `c0ddcfa9b` is unchanged, and a
final-HEAD quick rerun passed. After that verdict, on 2026-12-14 the owner answered the residue
question with "Retain and report it" and then instructed "Accept ADR-0093; proceed"; ADR-0093 is
accepted and the S006 plan is active. The verdict is not superseded: the S006 refusal-manifest
interface is being implemented on this candidate, and independent re-acceptance is outstanding.

## Closure update (2026-12-15)

S007 is **closed** on candidate branch `work/s007-reviewable-candidate-20261214` at HEAD
`a7c1204cf90c4c92d1e047ee6099916ba9ec7292` (source identical to `3c5078a58`, where S006 landed).

- **S006 closed** at `3c5078a58` (`plans/closure/sessionless-ide-surface-corrective/006-status.md`,
  receipt `s006-live-r1`), discharging the refusal-manifest interface gate. Its refusal guard
  reports 104 observed / 119 recorded; its toast guard 556 sites across 55 files / 644 entries;
  both self-tests pass. Its one scoped-tier exception is recorded in `006-status.md` §4.2 and §9.
- **Fresh final-HEAD receipts `s007-live-r4`** (`receipts/s007-live-r4/`): all four S007
  surfaces re-captured on 2026-12-15 in 48s at `330d767d4` (source identical to `3c5078a58`) with
  binary SHA-256 `ad5c91bf…`, because S006 added `TestRunHistory` arms to
  `workspace_dashboard.rs` and `work_orders.rs`, `PromoteShellOutput` to `session_seam.rs`,
  and the rerun authority to `daemon_jobs.rs`. Focused tests at that HEAD: composer 133, seam 9,
  workspace_dashboard 83, task 108, observe 38, prompt 126, presence 10; quick **148/0 in 76.7s**.
  `s007-live-r3` remains the package bound to `c0ddcfa9b` (its capture files unchanged; its
  README carries an earlier acceptance annotation), and `s007-live-r2` remains the historical
  mixed-tree package.
- **Independent re-acceptance 2026-12-15** on HEAD `a7c1204cf`: **S007 PASS to close**, S006 PASS
  to close, S002 PASS ready to close; no blocker or high finding. The verifier independently
  checked the retired literal/variant absence, the resolver and refusal ordering, the guard
  implementations and counts, the r4 provenance and frames, and the S002 evidence.
- **S002 closed** 2026-12-15 (`plans/closure/sessionless-ide-surface-corrective/002-status.md`)
  because S007 was its last acceptance condition.
- **Findings from the verifier**, dispositioned in `006-status.md` §9: the scoped-tier exception
  is accepted as recorded (not restated as green; a `--no-fail-fast` sweep before merge is
  recommended); registry/addendum rows are updated in this closure commit; the `start_run_rerun`
  tombstone rule text in `docs/refusal-disposition.toml` is imprecise and cannot be reworded
  through the sanctioned writer (which carries tombstones unchanged), so the correction of record
  lives in `006-status.md` §9; the manifest-backed refusal guard scans `crates/codegg-tui/src`
  only, noted.

§13 item 5 is met on the final HEAD: refusal guard 104/119, toast guard 556/55/644, quick 148/0,
clean tracked tree at capture (only the untracked package at run time). A final
`scripts/verify.sh quick` after the closure edits exited 0 at **148/0 in 77.5s**
(`evidence/closure-final/verify-quick.log`).

## 1. Executive finding

The S007 product behaviour is implemented and credibly receipted on the committed candidate
`work/s007-reviewable-candidate-20261214` at `c0ddcfa9b`. The retired literal `No active project
tab` and the variant `SessionCreateRefusal::ProjectTabUnavailable` are gone from production TUI
source. A missing project tab is materialized from project/workspace data rather than refused;
capacity and absent project/workspace remain honest data refusals. The candidate-bound
`s007-live-r3` package independently shows a never-seen launch, a tab-less selected project, a
prompt turn that opens its tab and receives a reply, read-only observation of the intended
session, and a task sheet that opens, cancels and schedules nothing. Independent re-acceptance on
the committed candidate plus `s007-live-r3` (2026-12-14) returned FAIL solely on the then-unmet
S006 refusal-manifest interface and then-open S006 rerun/session-residue owner decision; it
confirmed the product outcome, clean candidate tree and §11 logs, with no confirmed high/medium
product defect. The owner subsequently answered the residue question ("Retain and report it") and
accepted ADR-0093 ("Accept ADR-0093; proceed"), making S006 active; the S006 refusal-manifest
interface is now being implemented and remains an acceptance gate.

S007 still cannot be accepted or closed. The original review found §13 criterion 5 failing:

- At the originally reviewed commit `cac168cd7` and mixed tree, `scripts/verify.sh quick` was red
  at **146 guards passed, 2 failed**: `scripts/check_no_session_named_refusals.py` (31 problems)
  and `scripts/check_toast_disposition.py` (35 problems). That report is historical: on 2026-12-14
  the owner authorized sanctioned manifest writers. The candidate committed the toast writer and
  reconciled manifest in `c0ddcfa9b`; its toast guard and committed fragment refusal guard pass,
  and `scripts/verify.sh quick` exits 0 (148 guards passed, 0 failed in 83.8s). The mixed
  worktree remains mixed and untouched; the candidate is committed and re-attested with
  `s007-live-r3`, and the S006 refusal-manifest interface is now in implementation on the
  candidate.
- The original mixed worktree shared unrelated M001/M002/M003/S006/LSP/config/desktop work with
  S007; the isolated candidate branch separates S007 and is committed. ADR-0093 is accepted
  (2026-12-14), while the S006 refusal-manifest interface and independent re-acceptance remain
  outstanding. The owner's residue answer is part of the accepted decision.

The missing closure record problem is addressed only as this honest status record; a closure record
claiming completion is not written.

## 2. Acceptance criteria (§13)

| # | Criterion | Evidence inspected | Result |
|---|---|---|---|
| 1 | `grep -rn "No active project tab" crates/codegg-tui/src` has no production hit | source grep: no matches in `crates/codegg-tui/src`; remaining hits are historical plan/closure text and disposition-manifest message records | met |
| 2 | `SessionCreateRefusal::ProjectTabUnavailable` does not exist | repo grep: only historical plan/closure references; `commands/session_seam.rs::SessionCreateRefusal` has `CoreClientUnavailable`, `ProjectContextUnavailable(String)`, `CommandChannelUnavailable` | met |
| 3 | Fresh launch in a never-seen directory, Workspace view, select a project with no tab, type a prompt: tab opens and turn starts, proved by a tui-test frame | `fresh/` (trust box over painted IDE, workspace binding, trust row) plus `prompt/before.png|txt`, `prompt/after.png|txt`, `before/after-tab-manifest.json`, `after-manifest-collection.txt`, provider reply and new session row | met |
| 4 | `/observe` and the task sheet act in the same state | `observe/before|after.png|txt`, manifests and collections show target absent then materialized, `OBSERVED SESSION · READ-ONLY` for the seed session, no new session; `task/before|task-mode|after|after-cancel.png|txt`, manifests, `schedule-count.txt=0`, no new session | met |
| 5 | `scripts/verify.sh quick` green; only intended uncommitted paths | Final-HEAD `s007-live-r4/verification/verify-quick.log`: `scripts/verify.sh quick` exits 0 at **148/0** in 76.7s with workspace type-check passed; refusal guard 104 observed / 119 recorded; toast guard 556 sites across 55 files / 644 entries; both self-tests pass; clean tracked tree at capture with only the r4 package untracked. S006 landed at `3c5078a58` and closed. | met |

## 3. Requirement-to-evidence matrix (§§6–12, §15)

| Requirement | Evidence | Result |
|---|---|---|
| §6 resolver order, capacity, no-project, no-workspace, never close tabs | `commands/workspace_dashboard.rs`: `resolve_composer_target`, `begin_composer_target_resolution`, `ComposerRefusal::{NoProject, TabCapacity, WorkspaceUnavailable, ResolutionInProgress}`, `find_workspace_target_tab`, `selected_workspace_target`; resolver tests in `commands::workspace_dashboard::tests` (82 passed in candidate r3) cover existing tab, selected workspace, ambiguity, capacity, no project, no workspace, last-tab fallback, stale/reconnect/cancel | met |
| §6 seam: resolver in capture path; variant deleted | `commands/session_seam.rs::with_session`, `start_pending_session_create`, `has_bound_session`; deferred `SessionCreate` waits for target materialization and validates live context/tab; 9 seam tests passed including `selected_workspace_action_replaces_mismatched_bound_session_with_target_session` and `runs_immediately_when_a_session_matches_the_active_tab` | met |
| §6 prompt: resolve before route token | `app/prompt_turn.rs::{send_prompt_with_target, session_matches_target}`; Workspace selection resolves/pends before capture; session reuse requires exact tab/project/workspace/session identity; `NoProject` is the only project refusal; 129 prompt tests passed in candidate r3 including `prompt_for_workspace_b_does_not_reuse_workspace_a_session`, `supplied_prompt_target_must_match_the_live_active_tab`, `stale_route_completion_cannot_bind_or_submit` | met |
| §6 task: typed `capture_route` and callers | `commands/work_orders.rs::capture_route` returns `Result<UiRouteToken, ComposerRefusal>`; mounted `TaskView`/`TaskSchedule` route by captured project/workspace, materialize via `ProjectGet` (`PendingTaskViewProjectResolution` / `PendingTaskScheduleProjectResolution`, `apply_task_project_materialized` / `apply_task_schedule_project_materialized`), cancel stale selections, report capacity; 107 task tests passed in candidate r3 including `mounted_task_view_captures_captured_workspace_tab_while_another_workspace_tab_is_active`, `schedule_confirmation_materializes_captured_workspace_and_submits_captured_route`, `schedule_confirmation_at_capacity_reports_refusal_without_opening_or_closing_tabs`, `closing_schedule_sheet_cancels_pending_materialization_and_late_apply_opens_no_tab` | met |
| §6 presence, observe, session switch | `commands/presence.rs::show_collaborators`/`refresh_collaborators`, `commands/observe.rs::dispatch_observe`, `commands/sessions.rs::start_activate_session` use `begin_composer_target_resolution`; command intent tests in `workspace_dashboard`: `collaborator_actions_resume_once_for_the_materialized_project`, `observe_resumes_against_the_materialized_project`, `session_switch_resumes_on_a_tab_for_the_composer_project`; observe filter 38 passed; presence filter 10 passed | met |
| §6/§10 manifest project entries and guard fixtures | Final HEAD `a7c1204cf`: `scripts/check_toast_disposition.py --self-test` and live guard pass (556 sites across 55 files / 644 entries); the manifest-backed `scripts/check_no_session_named_refusals.py --self-test` and live guard pass (104 observed / 119 recorded); both manifests were written by their sanctioned `--write --decisions FILE` writers from reviewed decisions (toast reconciled at `c0ddcfa9b`; refusal manifest at `3c5078a58`). | met |
| §7 WP-A–F / §10 tests | resolver outcomes, seam, prompt, task, presence/observe/session-switch, stale/capacity/no-project tests present and selected by §11 filters; final-HEAD r4 rerun: composer 133, seam 9, task 108, observe 38, workspace_dashboard 83, prompt 126, presence 10, plus both guard self-tests | met |
| §8 failure, cancellation, restart, capacity, no-workspace | stale route/generation/selection completions drop; cancellation consumes pending intents; capacity checked before opening and never closes tabs; resolver activates existing tab first; `app/state/execution_context.rs::resolve_active` now reports `No project is selected; choose a project first.` with a test asserting no tab wording | met |
| §9 compatibility and migration | S007 paths are frontend resolution only; no S007 wire, storage or config migration. (Unrelated dirty tree changes are outside S007 and are not attributed to it.) | met for S007 paths |
| §11 commands | final-HEAD r4 rerun (`s007-live-r4/verification/`): `composer`, `seam`, `task`, `observe`, `workspace_dashboard`, `prompt`, `presence`, refusal guard self-test/live, toast self-test/live all passed; `verify.sh quick` exits 0 at 148/0 in 76.7s with workspace type-check passed. Prior r2/r3 logs remain historical. `verify.sh full` was not run. | met |
| §12 documentation | `architecture/tui.md` (S007 contract, no stale `ProjectTabUnavailable`, source verification) and `.opencode/skills/tui/SKILL.md` updated together; S007 plan, follow-up, addendum and registry point to the open gates | met |
| §15 closure evidence | resolver/tests, isolated receipts (`s007-live-r4` at final HEAD plus `s007-live-r3` at `c0ddcfa9b`), guard fixtures and independent re-acceptance PASS present | met |

Additional trace from independent review: the only `.ok()` on `capture_route` is
`commands/work_orders.rs::persist_task_model_best_effort`. It runs only from
`apply_task_create_success` after a successful `WorkOrderCreate`, when the captured target tab
already exists; the optional route only names the background scope for a best-effort preference save.
It does not gate the task action or any user mutation, and any save failure is surfaced by
`apply_task_model_pref_saved`. No reachable user-visible refusal is swallowed there.

## 4. Live receipt provenance

### Final-HEAD package (`s007-live-r4`)

- Captured 2026-12-15T02:35:45Z–02:36:33Z at candidate HEAD
  `330d767d4711781ff08aceedf61b6a34b762260d` (source identical to `3c5078a58`; the intervening
  commits are `plans/`-only), clean tracked tree (`git_diff_stat_lines=0`,
  `git_diff_sha256=e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`,
  `git_status_sha256=eefd8ffbaab6ce8b75188da679b00df3bda3e4f73cac50288c2d7740b9935570`, only the
  r4 package untracked). Binary `target/debug/codegg` SHA-256
  `ad5c91bfb3dc63b8229400265a0e477a511ff5ddf1e553653b27af855b495d5b`, 521,817,872 bytes, mtime
  `2026-12-15T02:02:12Z` — the same build `s006-live-r1` used.
- Isolation: per-surface `HOME`/`CODEGG_DAEMON_HOME`/`CODEGG_TUI_CONFIG` and workspaces under
  `target/s7r` (cleared before the run), `tui-test` home `target/t`; loopback provider
  `127.0.0.1:57015`, PID 57015, model `openai/s007-synthetic`, dummy token, 14 `GET /v1/models`
  + 8 `POST /v1/chat/completions`; no owner catalog/trust/`~/.codegg` access. Synthetic fresh
  trust row `.../target/s7r/w/fresh-project|allowed`; fresh binding
  `ddb8605d-1658-47f3-a10a-6c036faa59e0|.../target/s7r/w/fresh-project|a12f70fc-bd5d-4228-bbac-826547c84bab|tui-launch`.
- Fresh: never-seen launch shows the `Agent Access` trust box over the painted IDE, then
  `Ask anything` with `PROJECTS` listing `fresh-project`.
- Prompt: seed `291f5405-b23d-4831-894e-b7f93fcdfff6`, anchor project
  `96584f35-c80b-4a8b-9628-08377140d47f`, target project `5bffb4f3-0c0f-434f-9feb-5fef6d0ddd39`,
  target workspace `81a9d241-7be2-4ca4-b8f7-63ce46c808e7`; before anchor-only, after target tab
  with new session `6a5fd41a-dfbc-4fac-9812-fe09d2002657`, prompt `S007_PROMPT_NO_TAB_ACTION` and
  `S007_SEED_REPLY`.
- Observe: seed `ff36c625-adf0-471c-9512-7bb4a2bfe393`, anchor project
  `779c188d-3f88-42f2-9592-a0c240b21ba1`, target project `996b2fbc-8600-4860-b2fd-9d6ecd58e99c`,
  target workspace `8b3b9349-5514-4a8d-acac-961bec7f1949`; before anchor-only, after target tab
  with `active_session_id=None`, `OBSERVING … (read-only) · live`, only the seed session,
  `schedule-count=0`.
- Task: seed `cfc319f0-677a-42ca-a27f-4c3e38ea3c9b`, anchor project
  `d9e63e9d-1355-4f76-9787-6331675ac28f`, target project `a235dc6d-b707-4174-a875-990a7af66723`,
  target workspace `c1bb8b05-6c82-41e3-a6a7-339df4f2b9ca`; before anchor-only, task-mode/after
  target tab with `active_session_id=None`, `Schedule Task` sheet with task
  `S007 task-sheet evidence draft; do not schedule`; after Esc the draft remains, only the seed
  session exists, `schedule-count=0`.
- Verification logs at the same HEAD are in `s007-live-r4/verification/` (focused tests, guards,
  quick 148/0 in 76.7s). The bootstrap/continuity caveat and limits in the r4 README match r3.

### Candidate-bound package (`s007-live-r3`)

- Candidate committed at `work/s007-reviewable-candidate-20261214` HEAD
  `c0ddcfa9b0499f891f05bbe4d2b3952eb763c744`; clean tracked tree at capture
  (`git_diff_stat_lines=0`,
  `git_diff_sha256=e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`,
  `git_status_sha256=621faa59d23f7c673f2244c07d23526210837e1b0fa0da2293b5ce59c3e24f71`, only
  the r3 package untracked). Binary `target/debug/codegg` SHA-256
  `2f347d0a0d22e0e9f794921b5dc41f3ffbf112575a463f901951aa4c4882d872`, 521,106,064 bytes, mtime
  `2026-12-14T21:26:49Z`, built with `cargo build --locked -p codegg-cli --bin codegg`.
- Isolation: per-surface `HOME`/`CODEGG_DAEMON_HOME`/`CODEGG_TUI_CONFIG` and workspaces under
  `target/s7r`, `tui-test` home `target/t`; loopback provider `127.0.0.1:62248` PID 28986,
  model `openai/s007-synthetic`, dummy token, 14 `GET /v1/models` + 8 `POST /v1/chat/completions`
  requests, no owner catalog/trust/`~/.codegg` access; trust rows are synthetic only and the fresh
  binding is
  `9b09f309-3585-4175-8ed3-bb21fa81160f|.../target/s7r/w/fresh-project|a16fc205-d6cb-476e-bac4-de9be4f33069|tui-launch`.
- Fresh: never-seen launch shows the `Agent Access` trust box over the painted IDE, then
  `Ask anything` with `PROJECTS` listing `fresh-project`.
- Prompt: seed `651320d0-c6bb-4cf7-ba42-68e79c6eeba7`, anchor project
  `5aecfeeb-9a1c-492d-b442-d8755c107444`, target project `854b8cc5-5c01-44f6-8892-f2a9624ad190`,
  target workspace `51864593-33e3-44de-a509-07e559420015`; before anchor-only, after target tab
  with new session `d6f5f530-1d52-4d55-a865-2d5125663f66`, prompt `S007_PROMPT_NO_TAB_ACTION` and
  `S007_SEED_REPLY`; `schedule-count=0`.
- Observe: seed `d6832e59-a990-49af-b7c3-4f2193676fa7`, anchor project
  `e6ceb9b9-a844-4ee9-be05-42c4c4d121bf`, target project `f685830e-4460-4fdc-88b6-b412360c3e21`,
  target workspace `da240dce-ca98-4454-916e-1cc12bf94d51`; before anchor-only, after target tab
  with `active_session_id=None`, `OBSERVING ... (read-only) · live` / `OBSERVED SESSION ·
  READ-ONLY`, only the seed session, `schedule-count=0`.
- Task: seed `6e42c3db-7b4c-45af-9900-3b8549816dff`, anchor project
  `28d613ac-f14b-4016-8c26-e8a0b4611364`, target project `94493cd6-d576-48ea-89e1-c6a9fe3629bc`,
  target workspace `74d0b55f-3b34-450f-bd50-67f811d3491a`; before anchor-only, task-mode/after
  target tab with `active_session_id=None`, `Schedule Task` sheet with task
  `S007 task-sheet evidence draft; do not schedule` and model `openai/s007-synthetic`; after Esc
  cancel the draft remains, only the seed session exists, `schedule-count=0`.
- Bootstrap/continuity caveat, manifest schema nulls, F12 stability (1 attempt per collection) and
  no-visible-tab limits match r2 and are documented in the r3 README and per-surface collection
  files.

### Historical mixed-tree package (`s007-live-r2`)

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
manifests were reconciled; the candidate scope excludes S006's refusal-manifest work. The committed
candidate `c0ddcfa9b` carries:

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
- `scripts/verify.sh quick` → exit 0: **148 guards passed, 0 failed** in 83.8s; workspace
  type-check passed (log
  `plans/closure/sessionless-ide-surface-corrective/receipts/s007-live-r3/verification/verify-quick.log`).

These commands were rerun on the committed candidate and logged under
`plans/closure/sessionless-ide-surface-corrective/receipts/s007-live-r3/verification/`. No
manifest was hand-edited, no guard was weakened, and no policy was inferred. The S006
refusal-manifest interface landed at `3c5078a58` and S006 closed on 2026-12-15: the
manifest-backed refusal guard passes at **104 observed / 119 recorded**, the toast guard at
**556 sites across 55 files / 644 entries**, both self-tests pass, and `scripts/verify.sh quick`
exits 0 at **148/0** in 76.7s on final HEAD (logs in `s007-live-r4/verification/`). On 2026-12-14
the owner accepted ADR-0093 ("Accept ADR-0093; proceed") and answered the temporary Action-session
residue question with "Retain and report it"; S006 implements retention and reporting (no
automatic cleanup or retry) for an empty unlisted locator left after a denied rerun or ambiguous
create. The gate is satisfied.

## 6. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| resolved | S006 refusal-manifest interface landed at `3c5078a58` and closed 2026-12-15; independent re-acceptance on `a7c1204cf` passed | Gate satisfied; S007 and S002 closed 2026-12-15 | None |
| resolved | Independent re-acceptance on `a7c1204cf` + `s006-live-r1` + `s007-live-r4` returned PASS for S006, S007 and S002 (2026-12-15); the prior FAIL was solely on the since-landed S006 gate | Closed 2026-12-15 | None |
| low | Mixed worktree remains mixed (>160 dirty entries) and untouched; candidate is committed and reviewable | Mixed tree is not the review path; no candidate blocker | Keep the mixed tree untouched; use the committed candidate for review |
| low | Bootstrap relaunch weakens before-state continuity | Before-state is a restored live state; documented and bound by PID/mtime/F12 | Keep the caveat in acceptance review; no product change required |
| low | Manifest mtime has 1-second granularity (1s margin over launch marker) | Mitigated by live PID, F12 text hash and copy hash; no observed ambiguity | No action required; drive collection method remains explicit |
| low | No live post-subscription observer forwarding turn or task mutation in this package | Not claimed by this package; opening/cancelling proves sheet opening only | Optional supplementary receipt if a future acceptance scope requires live forwarding or mutation; not a substitute for the S007 criteria |
| info | `.ok()` on `capture_route` at `persist_task_model_best_effort` | Traced to a post-creation best-effort preference scope, not a user-action refusal | None required |

No high or medium product correctness/security defect was confirmed in the inspected S007 paths.
Workspace A/B identity is explicit, cross-workspace session reuse is refused, stale completions
drop, capacity never closes tabs, observer remains read-only with cleanup tests passing, trust is
untouched by S007 paths, and S007 adds no wire/storage/config migration.

## 7. Roadmap disposition

S007 is **closed 2026-12-15** after independent re-acceptance PASS on candidate HEAD
`a7c1204cf` with the `s007-live-r4` receipts. This record keeps the review history (the
2026-12-14 review and the FAIL solely on the then-open S006 refusal-manifest interface /
residue-decision gate) and records the closure: S006 closed at `3c5078a58` (see
`006-status.md`), S007 closed here, and S002 closed the same day (see `002-status.md`) because
S007 was its last acceptance condition. S001's F1 (S005) and F2 (S006) are both discharged.
No other milestone status changes; S003 remains its own milestone.

## 8. Registry and roadmap updates

`plans/registry.md` and `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` name this
status record, the historical `s007-live-r2`, the `c0ddcfa9b`-bound `s007-live-r3` and the
final-HEAD `s007-live-r4` receipts, and the 2026-12-15 closure with independent re-acceptance
PASS. `plans/implementation/sessionless-ide-surface-corrective/007-a-project-tab-is-not-a-permission.md`
and its acceptance follow-up point at the same evidence and are marked closed.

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

Re-verified 2026-12-14 on committed candidate branch `work/s007-reviewable-candidate-20261214` at
`c0ddcfa9b0499f891f05bbe4d2b3952eb763c744`: clean tracked tree; toast writer's
`--write --decisions FILE` path and 14-case self-test; written `docs/toast-disposition.toml`
(555 observed, 645 entries); committed fragment refusal guard and self-test; `s007-live-r3`
provenance/frames/manifests/collection records and `verification/` logs (focused tests, guards,
and `scripts/verify.sh quick` exit 0 at 148/0 in 83.8s; binary SHA-256 `2f347d0a…`). Independent
re-acceptance on receipt HEAD `fcf322a27` returned FAIL solely on the S006 refusal-interface /
rerun-session-residue gate; no confirmed product defect. S007 remains active and not closed.

Re-checked 2026-12-14 after the owner's residue answer: proposed
`plans/adrs/ADR-0093-historical-test-reruns-use-source-session-authority.md` (Option D; owner
disposition "Retain and report it" recorded; owner acceptance not recorded), the S006 plan's
proposed/not-ready status and ADR-0093 gate, and S007's plan, follow-up, roadmap and registry
records. No S006 code, refusal manifest/interface, or guard changed in the candidate; S006 remains
proposed, S007 remains active and not closed.

Re-checked 2026-12-14 after the owner's acceptance instruction ("Accept ADR-0093; proceed"):
`ADR-0093` now records Option D accepted 2026-12-14, the S006 plan is active with its handoff
gate satisfied, and the registry, roadmap, ADR index and S007 plan/follow-up reference the
accepted decision. The refusal-manifest interface and code remain to be implemented and
receipted; S007 remains active and not closed.

Re-verified 2026-12-15 on candidate HEAD `a7c1204cf` (source identical to `3c5078a58`):
`s007-live-r4` provenance/frames/manifests (fresh, prompt, observe, task) and `verification/`
logs (composer 133, seam 9, workspace_dashboard 83, task 108, observe 38, prompt 126, presence 10;
refusal guard 104/119; toast guard 556/55/644; quick 148/0 in 76.7s), `s007-live-r3` capture
files unchanged since `fcf322a27` (README annotated with the verdict), `s006-live-r1` and
`006-status.md`, the retired literal/variant grep, and the independent re-acceptance verdict of
2026-12-15 (S006 PASS to close, S007 PASS to close, S002 PASS ready to close). S007 is closed.
