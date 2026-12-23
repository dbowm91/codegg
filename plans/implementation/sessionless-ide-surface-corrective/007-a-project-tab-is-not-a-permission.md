# Sessionless IDE Surface Milestone 007 — A project tab is not a permission

Status: closed 2026-12-15 — closure record `plans/closure/sessionless-ide-surface-corrective/007-status.md`; final-HEAD receipts `s007-live-r4` (source `330d767d4` = `3c5078a58`); independent re-acceptance PASS on candidate HEAD `a7c1204cf`; S006 and S002 closed the same day
Acceptance follow-up: `plans/implementation/sessionless-ide-surface-corrective/007-acceptance-follow-up.md` (records the committed candidate baseline and outstanding evidence).
Acceptance status: `plans/closure/sessionless-ide-surface-corrective/007-status.md` (actual outcome: closed 2026-12-15 after independent re-acceptance PASS).
Receipt packages: `plans/closure/sessionless-ide-surface-corrective/receipts/s007-live-r4/` (final-HEAD candidate-bound), `receipts/s007-live-r3/` (candidate-bound at `c0ddcfa9b`) and `receipts/s007-live-r2/` (historical mixed-tree evidence).
Repository baseline: `58a98df44` on `feat/auto-20261128-eff72923`

Source roadmap: `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` §2 (I3), §7
Predecessor plan: `plans/implementation/sessionless-ide-surface-corrective/002-project-identity-and-agent-trust.md`
Predecessor record: none. S002 has not been closed; this plan is the remaining condition for that
closure, not a reopening of its landed work.
Authorizing decisions: `plans/adrs/ADR-0085-actions-bind-a-session-on-demand.md` (accepted),
`plans/adrs/ADR-0086-project-agent-trust-is-a-directory-grant.md` (accepted)
Depends on: milestone 006 for the refusal disposition manifest and its guard (interface dependency; S006 is active and ADR-0093 is accepted 2026-12-14)
Primary class: invariant

## Status vocabulary

Implementation and acceptance work is active under the owner's direction. On 2026-12-14 the owner
authorized sanctioned manifest writers; the committed candidate `c0ddcfa9b` carries the toast
writer, reconciled toast manifest and matching policy docs, and `scripts/verify.sh quick` passes
there (148/0 in 83.8s; `s007-live-r3/verification/verify-quick.log`). On 2026-12-14 the owner also
answered the temporary Action-session residue question with "Retain and report it"; on
2026-12-14 the owner also instructed "Accept ADR-0093; proceed", so ADR-0093 is accepted and S006
is active for implementation on the isolated candidate branch. The S006 plan records retention and
reporting (no automatic cleanup or retry) for an empty unlisted locator left after a denied rerun
or ambiguous create. Acceptance remains open on the S006 refusal-manifest interface now in
implementation and independent re-acceptance; re-acceptance on the committed candidate returned
FAIL solely on the then-open gate while confirming the S007 product outcome. Active does not mean
the milestone has been accepted.

## 1. Objective (one bounded outcome)

A missing project **tab** never refuses an action: the frontend opens the tab its composer already
targets, then acts. The only project-shaped refusal left names a missing **project**, which is data.

## 2. Why this milestone is ready

- The project already exists before the first frame. S002 established that launch bootstrap registers
  the launch directory (`ProjectCatalog::register_local_project` inserts into `logical_project`), and
  its live receipts prove a never-seen directory asks the trust box while the rest of the IDE paints.
- Materializing a tab is local and already supported: `ProjectTabs::add_and_activate`,
  `find_by_project`, `ProjectTabState::empty` and `ProjectTabs::active` in
  `crates/codegg-tui/src/app/state/project_tabs.rs`.
- The on-demand session seam exists (ADR-0085, S001/S005 closed), so the only refusal the seam has
  left is the tab it cannot name.
- Milestone 006 replaces the fragment list with a recorded disposition per refusal literal, which is
  the mechanism this plan extends to the project subject. Until 006 lands, this plan uses the same
  manifest shape; the resolver work is independent of that ordering.

## 3. Current implementation evidence

The tab is resolved in one function and refused in five places:

| Site | What it does |
|---|---|
| `commands/workspace_dashboard.rs:87` `composer_tab_id` | Workspace view: `find_by_project(selected)`, which misses when the selected project has no tab. Otherwise `app.active_tab_id()`, which is `None` when no tab exists at all. |
| `commands/session_seam.rs:283` `capture_create_scope` | Maps that `None` to `SessionCreateRefusal::ProjectTabUnavailable`, rendered as `No active project tab`. |
| `commands/work_orders.rs:3296` `capture_route` | The same `None` refuses the whole task surface: `prefetch_task_model`, `open_task_sheet_for_prompt`, `confirm_task_schedule`, `place_new_work_order_in_lane`, `start_trigger_create`, `refresh_trigger_for_selected`, `revoke_trigger_for_selected`, `rotate_trigger_for_selected`, `start_task_view_refresh`, `fetch_selected_task_detail`, `start_lane_reorder`, `mutate_selected_task`, `open_selected_task`. |
| `app/prompt_turn.rs:242-259` | When a session must be created, a `None` tab becomes `No active project tab; choose a project before sending` and the turn does not start. |
| `commands/presence.rs:273`, `commands/observe.rs:642` | `No active project — open a project tab first`, a usage dialog that instructs the user instead of acting. |
| `commands/sessions.rs:155` | `Cannot switch sessions without an active project tab`. |

**Reachability.** The Workspace view branch is reachable without touching storage: select a project
that has no open tab, and `find_by_project` misses. The "no tab at all" branch needs proof —
`ProjectTabs::close_fallback_tab` suggests the collection never empties — and WP-A must either prove
it unreachable by test or keep it and materialize the launch project's tab.

**Why the original verification did not catch it.** S002's receipts drove one launch directory with
one tab, and the seam's tests build an app that already has one. The selected-project-without-a-tab
path is only reachable through the Workspace view, which none of those receipts opened.

**A distinction this plan keeps.** `commands/panels.rs:491` refuses with
`PanelFill::Cannot("no active project")`. That is a missing **project**, which is data, and it stays.
The class this plan removes is the missing **tab**.

## 4. Invariants that must not regress

- Every launch directory resolves to a project before the first frame (roadmap I3). Untouched.
- A refusal names missing data or a permission; a missing tab is neither.
- Opening a tab is local, non-destructive, and never changes which project the user selected. It
  opens the tab for the project the composer already targets.
- The route token stays honest. `UiRouteToken` carries the tab id, so the tab must be materialized
  **before** the token is built; materializing it afterwards would make the request stale on arrival.
- Agent trust is untouched. Opening a tab is not an agent session and never raises the trust box.
- One authority: milestone 006's manifest gains `subject = "project"` entries; there is no second
  guard.

## 5. Scope

**In:** one resolver in `workspace_dashboard.rs`; the seam's `ProjectTabUnavailable`; prompt
submission; the task surface's `capture_route` and its fourteen callers; presence, observe and the
session switch; the manifest's project entries; receipts.

**Out:** project registration and the trust dialog (S002, landed and receipted); the daemon's
`TurnSubmit` trust gate; the genuine no-project data state; tab UI (rendering, hotkeys, restore);
renaming durable `workspace` identifiers.

## 6. Required production changes

### The resolver

`commands/workspace_dashboard.rs` gains one materializing resolver:

```rust
pub(crate) fn resolve_composer_target(
    app: &mut App,
) -> Result<(ProjectExecutionContext, ProjectTabId), ComposerRefusal>
```

Order of resolution:

1. Read the composer's project: the Workspace view's selected project, else the active tab's project,
   else the launch project.
2. If that project has a tab, activate it and return it.
3. If it has none and the tab collection is below `is_at_capacity`, open one with
   `ProjectTabState::empty` and `add_and_activate`, then return it.
4. At capacity with no tab for the project, refuse with `ComposerRefusal::TabCapacity` — capacity is
   data, and the message names it.
5. With no project at all, refuse with `ComposerRefusal::NoProject` — also data.

The read-only `composer_execution_context` and `composer_tab_id` stay for callers that must not
mutate; the resolver is the only path allowed to open a tab.

### The seam

- `commands/session_seam.rs` — delete `SessionCreateRefusal::ProjectTabUnavailable` and call the
  resolver in `capture_create_scope`. The seam's other refusals are unchanged.

### The callers

- `app/prompt_turn.rs` — call the resolver; `NoProject` becomes the only project refusal.
- `commands/work_orders.rs` — `capture_route` calls the resolver; the fourteen entry points keep
  their existing failure plumbing for genuine errors.
- `commands/presence.rs`, `commands/observe.rs` — resolve and act; the usage dialog remains only for
  `NoProject`.
- `commands/sessions.rs:155` — resolve the tab instead of refusing the switch.

### The manifest

- `docs/refusal-disposition.toml` (milestone 006) — project-subject entries for every project-named
  refusal: `data-state` for `no active project`, `TabCapacity` for capacity, `removed` for the tab
  refusals this plan deletes.
- `scripts/check_no_session_named_refusals.py` — no new file; its selection covers both subjects.

## 7. Ordered work packages

### WP-A — the resolver

Intent: one function owns "which tab does the composer target, and open it if needed".
Changes: `resolve_composer_target`, `ComposerRefusal`, and the tab-capacity branch.
Evidence: unit tests for the four outcomes — existing tab, missing tab opened, capacity refusal,
no-project refusal — plus a test proving whether the no-tabs-at-all branch is reachable.

### WP-B — the seam

Intent: the seam stops introducing a tab refusal.
Changes: `capture_create_scope` uses the resolver; `ProjectTabUnavailable` deleted.
Evidence: a test that `with_session` on a tab-less selected project binds a session and never emits
`No active project tab`.

### WP-C — prompt submission

Intent: a prompt from the Workspace view starts.
Changes: `prompt_turn` uses the resolver before building the route token.
Evidence: a test that a prompt in the Workspace view with a tab-less selected project opens the tab,
creates the session and submits; and that the token's tab id matches the tab that was opened.

### WP-D — the task surface

Intent: scheduling, triggers, lanes, task detail and the task sheet act.
Changes: `capture_route` uses the resolver.
Evidence: one test through a representative entry point plus the no-project path; the shared
resolver proves the rest, and the plan's acceptance requires a grep for the deleted literal.

### WP-E — presence, observe and the session switch

Intent: the remaining project-tab copy is deleted by making the verb act.
Changes: the three sites call the resolver.
Evidence: unit tests that each opens with no session and no tab.

### WP-F — the manifest and receipts

Intent: the class is gated and the behaviour is frame-proven.
Changes: project-subject manifest entries; tui-test receipts.
Evidence: a fresh launch in a never-seen directory; the Workspace view selects a project with no tab;
a prompt submits and the tab appears. Plus `/observe` and the task sheet.

## 8. Failure, cancellation, restart, contention semantics

- Tab capacity: the refusal names capacity and never closes a user's tab to make room. Removing the
  oldest tab automatically is out of scope and would be destructive.
- The selected project changes between capture and response: the route token's stale guard rejects
  the response, exactly as today. The resolver runs inside the capture so the token and the tab
  agree.
- The trust box is open when a tab is materialized: the tab opens; the box is unaffected, because a
  tab is not an agent run.
- Restart: restored tabs come from the restore plan; the resolver is idempotent and only opens when
  the target project has no tab.
- A project that exists with no workspace identity: report it as data; do not open a tab with an
  empty scope.

## 9. Compatibility and migration

- No wire change, no storage change, no config key. The change is frontend resolution plus deleted
  refusals.
- Existing tabs and restore plans are unaffected: the resolver activates an existing tab before it
  considers opening one.

## 10. Required tests

- `resolve_composer_target`'s four outcomes.
- The seam's tab-less bind.
- Prompt submission from the Workspace view with a tab-less selected project.
- One task-surface entry point plus the no-project path.
- Presence, observe and the session switch.
- The guard's project-subject fixtures, including a reworded tab refusal.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib -- composer
cargo test -p codegg-tui --lib -- seam
cargo test -p codegg-tui --lib -- task
cargo test -p codegg-tui --lib -- observe
python3 scripts/check_no_session_named_refusals.py
python3 scripts/check_no_session_named_refusals.py --self-test
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/tui.md` — how the composer target is resolved, and that a tab is materialized rather
  than demanded.
- `.opencode/skills/tui/SKILL.md` — the rule.
- `architecture/workspace.md` and the project-lifecycle section that describes tab ownership, if the
  resolver introduces a second way a tab appears.
- The roadmap's S007 row and the registry row.

## 13. Acceptance criteria (externally observable)

- `grep -rn "No active project tab" crates/codegg-tui/src` returns no production hit.
- `SessionCreateRefusal::ProjectTabUnavailable` does not exist.
- A fresh launch in a never-seen directory, Workspace view, select a project with no tab, type a
  prompt: the tab opens and the turn starts, proved by a tui-test frame.
- `/observe` and the task sheet act in the same state.
- `scripts/verify.sh quick` is green, and the only uncommitted paths are the intended ones.

## 14. Stop conditions

- The tab-capacity decision needs a product answer (which tab to close, or none). Report it; do not
  close a user's tab.
- A project can exist with no workspace identity in a way the resolver cannot serve. Report the
  shape; do not invent one.
- The Workspace view's selected project turns out not to be a project the app can open a tab for.
  Report the ownership gap rather than widening the resolver into project registration.

## 15. Closure evidence required

- The resolver and its tests, with the deleted refusal named.
- One receipt per surface: prompt, observe, task sheet.
- The guard's project-subject fixtures.
- Closure record `plans/closure/sessionless-ide-surface-corrective/007-status.md`.
- With 007 closed and S002's landed work evidenced, S002's closure record can be written; this plan
  does not write it, and S002 stays unclosed until it exists.

## 16. Handoff notes

- Land milestone 006 first if it is not already in: this plan extends its manifest rather than
  creating a second one.
- Re-derive the fourteen task entry points and the five refusal sites before editing; the baseline is
  `58a98df44` and the tree moves.
- The tab is opened **before** the route token is built. Reversing that order makes every request
  stale on arrival — the failure is silent and looks like a daemon bug.
- Do not touch project registration, the trust grant or the trust dialog. They are S002's landed
  work and this plan's invariants depend on them.

## Source verification

2026-12-14 — checked the current resolver, retired-literal search and disposition guard reports; the original site inventory is historical. The acceptance follow-up records remaining evidence and dependencies.

2026-12-14 (committed candidate + r3) — rechecked committed candidate `c0ddcfa9b`'s `check_toast_disposition.py` writer and 14-case self-test, `docs/toast-disposition.toml` reconciliation (555 observed, 645 entries), committed fragment refusal guard self-test/live, `s007-live-r3/verification/verify-quick.log` exit 0 (148/0 in 83.8s), and candidate-bound `s007-live-r3` provenance/frames/manifests. Independent re-acceptance on receipt HEAD `fcf322a27` returned FAIL solely on the S006 refusal-manifest interface / rerun-session-residue gate; no confirmed product defect. S007 remains active and not closed.

2026-12-14 (owner residue disposition recorded) — rechecked proposed ADR-0093 and the S006 plan: the owner answered "Retain and report it", recording retention plus reporting for the temporary Action-session residue with no automatic cleanup or retry; ADR-0093 remains proposed and unaccepted, S006 remains proposed, and the candidate still lacks the refusal-manifest interface. No S007 code or guard changed; S007 remains active and not closed.

2026-12-14 (ADR-0093 acceptance recorded) — the owner instructed "Accept ADR-0093; proceed"; ADR-0093 is accepted and S006 is active on the isolated candidate branch. The S006 refusal-manifest interface is being implemented; no S007 code or guard changed in this record update. S007 remains active and not closed pending S006's interface and independent re-acceptance.

2026-12-15 (closure) — rechecked final-HEAD `s007-live-r4` receipts (fresh/prompt/observe/task; provenance `330d767d4`, binary `ad5c91bf…`), `s007-live-r4/verification/` (composer 133, seam 9, workspace_dashboard 83, task 108, observe 38, prompt 126, presence 10; refusal guard 104/119; toast guard 556/55/644; quick 148/0 in 76.7s), `s006-live-r1` and `006-status.md`, and the independent re-acceptance verdict of 2026-12-15 (S006 PASS, S007 PASS, S002 PASS). S007 is closed.
