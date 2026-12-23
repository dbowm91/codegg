# Command Surface Projects and Worktree Corrective Milestone 004 — The Worktree Picker and Switching

Status: blocked — hard dependencies M001 and M003, and **ADR-0077 must be accepted** before handoff

Repository baseline: `524bccff8` (`feat/auto-20261128-eff72923`; the only untracked paths at plan time are this line's own planning documents)

Source roadmap:

- `plans/subsystems/command-surface-projects-and-worktree-corrective-addendum.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`

Applicable ADRs:

- `plans/adrs/ADR-0077-command-form-argument-sources.md` — **proposed; not accepted. This milestone is blocked on it.**
- `plans/adrs/ADR-0033-directory-tied-project-identity-and-client-working-directory.md`
- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md`

Primary class: capability

Owner decision this plan implements: **`/worktree` must not deep link; it manages and switches between worktrees of the same project.** Bare `/worktree` brings up a box of the current project's worktrees that allows switching, creating and deleting; `/worktree ` lists `new` beside every available worktree so one is a selection away; `/worktree new` creates and switches with a generated name; `/worktree new <name>` uses the given name (2026-12-01). Creation is M005, deletion is M006; this milestone delivers the picker, the listing and switching.

## 1. Objective

Bare `/worktree` is a worktree manager for the current project: a box that lists that project's worktrees and switches to one. `/worktree <name>` switches directly. The deep link into the project surface is gone.

## 2. Why this milestone is blocked, and on what

Three dependencies, none of them optional:

1. **M001** — every blocked spelling includes the exact-name case, and a worktree name list is useless if selecting a value cannot run the form. M001 is `crates/codegg-tui/src/app/mod.rs`'s exact-match arm.
2. **M003** — the picker must list worktrees *of the current project*, and the surface that owns projects must already be spelled `/projects`; otherwise this milestone ships a worktree manager beside a command whose name contradicts it.
3. **ADR-0077** — the catalog must be able to declare that a form takes a worktree name whose values come from the daemon. The ADR is proposed and not accepted, so the schema change it authorises does not exist yet.

## 3. Current implementation evidence

- `/worktree`: `command_id: "worktree"`, `name: "/worktree"`, `aliases: &[]`, description `Open a workspace or worktree in the workspace view (/worktree)`, `kind: FrontendEffect`, one bare form. The description is the deep link, in words.
- `crates/codegg-tui/src/commands/workspace_dashboard.rs:994` — `dispatch_worktree(app, selector)` opens the dashboard through `open_workspace_dashboard_inner(app, false)` and then `begin_selector(selector)`. Because the bare form and bare `/workspace` paint the same surface, the two commands read as one, which is the defect the owner is correcting.
- The daemon already expresses everything this milestone needs, so no protocol is added: `ManagedWorktreeList { workspace_id, repository_id, run_id, include_removed }`, `ManagedWorktreeGet`, and `SessionLaunchPlacementDto::ExistingManagedWorktree { worktree_id }` for a launch onto an existing worktree.
- The project dashboard already loads a project's worktrees and branches (`WorkspaceWorktreesLoaded`, `WorkspaceBranchesLoaded`), so the picker reuses a loader rather than growing a second list.

## 4. Invariants that must not regress

- **No deep link.** Bare `/worktree` never paints the project surface. `/projects` is reached by `/projects`.
- **No affordance that does not work.** The box shows a create action only once M005 lands and a delete action only once M006 lands. A rendered verb that does nothing is the defect this line exists to remove, and it is worse than an absent one.
- **No second list.** The picker renders the daemon's `ManagedWorktreeList` answer. A frontend-owned cache of a project's worktrees is a second source of truth.
- **The project is the daemon's, not the frontend's.** The current project comes from the session binding, per ADR-0033; the frontend does not walk its own working directory to decide which project it is in.
- **An unknown name is a typed notice**, not a toast and not a dialog, which is the notice shape the worktree line already established.
- **A sessionless route is a named empty state**, not a store error. The `run_store_unavailable` failure recorded as F3 in `tui-workspace-central-surface-corrective` is the precedent to avoid.

## 5. Scope

### In scope

The catalog's argument-source declaration on the `/worktree` form; the frontend's implementation of that source; the picker box; switching through `SessionLaunch`; the removal of the deep link; the description; the catalog version; the docs that describe `/worktree` as an opener.

### Explicitly out of scope

Creating a worktree from nothing (M005); deleting one (M006); archiving; remote worktrees; branch management on the dashboard; a new `CoreRequest` family; retargeting the current session's workspace; the desktop's implementation of the argument source, which ADR-0077 rule 3 makes optional.

## 6. Required production changes

### Core/domain

`CommandForm` gains `argument_source: Option<ArgumentSource>` with `None` in `DEFAULT` and one variant, `WorktreeNames` (ADR-0077). The `/worktree` descriptor gains a second form: the worktree-name form, with `argument_required: true`, `argument_source: Some(ArgumentSource::WorktreeNames)`, and a summary naming the switch. Both forms stay `FrontendEffect`, matching today's descriptor and the fact that a switch is a launch the frontend issues. Bump `catalog_version()` by one and update its pinning test with the previous value recorded in place.

### Frontend or operator surface

`crates/codegg-tui/src/commands/workspace_dashboard.rs`: `dispatch_worktree` stops opening the dashboard and loses `begin_selector`. It gains the picker, which is a bounded list over the project's worktrees with a selection and a switch action. The composer's completion path gains a fallback: when the typed level is `/worktree` and the source resolves, the candidate rows are `new` (once declared) plus one row per worktree name, each dispatching the worktree-name form with that value.

The switch is `CoreRequest::SessionLaunch` with `SessionLaunchPlacementDto::ExistingManagedWorktree { worktree_id }`, resolved from the selected row. This is the frontend-initiated launch shape the dashboard's own launch already uses; the picker must carry the request's identity through rather than discarding it, which is the defect corrective `009-launch-identity` recorded on the dashboard path.

### Protocol and DTOs

None. Every request exists.

### Storage and migrations

None.

### Runtime and concurrency

The list is a bounded daemon read under the route's existing generation guard; leaving the route or closing the box cancels the frontend's pending request only, never daemon work. A late answer drops against a stale generation rather than repainting a closed box.

### Security and authorization

Switching is authorized where it already is — the launch path's own admission. The picker grants nothing: it lists what the daemon already says this caller may see, and the daemon's answer is the authority.

### Documentation and static guards

`check_command_catalog_ownership.py` must handle the new field and must fail a declared source on a form that does not require an argument (ADR-0077). `check_frontend_action_set.py` must stay green. `architecture/command.md`, `architecture/tui.md` and `docs/tui.md` stop describing `/worktree` as an opener.

## 7. Ordered work packages

### Work package A — the declaration (blocked on ADR-0077)

Add `argument_source` to `CommandForm` and the guard rule. Acceptance: every existing entry is unchanged with `None`; the guard fails a source on a non-argument form; the guard's self-test rejects an injected contradiction.

### Work package B — the value source

A bounded resolver that turns the current project's worktrees into candidate values, reusing the dashboard's loader rather than adding a list. Acceptance: names appear, no value appears twice, an empty project renders an empty state rather than an error.

### Work package C — the picker box

Acceptance: the box lists, filters and switches; `Esc` closes it without leaving the route; a sessionless route is a named empty state.

### Work package D — the deep link's removal and the information check

Acceptance: `/worktree` no longer paints the project surface; the picker carries everything the dashboard's worktree section carried, or that information is added to the picker first, or the section stays with a recorded reason. Removing a section that still held unique information is a regression, not a win.

### Work package E — direct dispatch

Acceptance: `/worktree <name>` switches; an unknown name is a typed notice and changes nothing.

### Work package F — the live receipt

Acceptance: an isolated environment at 150x45 shows the box listing real worktrees, a switch landing on the target, `/worktree <name>` switching directly, and an unknown name refused — text evidence per step.

## 8. Failure, cancellation, restart, and contention semantics

A launch that the daemon refuses is a typed refusal surfaced on the composer; the picker stays closed and no session is invented. Closing the box or leaving the route cancels the frontend's pending read. No restart state is written: reopening the picker is a fresh read, and no selection survives a restart.

## 9. Compatibility and migration

Catalog version bumps by one. The schema field is additive with a default, so no existing descriptor is edited to stay correct and no frontend is refused for not knowing the field. A frontend that ignores the source renders the form as argument-required, which ADR-0077 rule 3 declares conformant — the desktop therefore does not break and is not claimed to gain the feature.

## 10. Required tests

- Catalog: the worktree-name form exists, declares the source, and requires an argument; the bare form does not declare a source.
- Guard: a source on a non-argument form is rejected; the guard's self-test proves it.
- Resolver: a declared source yields one row per worktree plus the declared subcommands; no duplicate rows; an empty project yields an empty state.
- Picker: mount, list, filter, select, switch; `Esc` closes; sessionless is a named empty state.
- Deep link: `/worktree` does not open the project surface — asserted as an absence, which is the only way this regression can be caught.
- Direct: `/worktree <name>` switches; an unknown name is a notice and dispatches no launch.

## 11. Required verification commands

```bash
cargo test -p codegg-core -- command_catalog command_tree
cargo test -p codegg-tui --lib -- command_route
cargo test -p codegg-tui --test tui_render -- worktree
python3 scripts/check_command_catalog_ownership.py --self-test
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_frontend_action_set.py
cargo fmt && git diff --check
scripts/verify.sh scoped
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/command.md` (the argument-source field and the fold grammar), `architecture/tui.md` (the `/worktree` description and the completion surface), `docs/tui.md`, the help overlay and `CHANGELOG.md` — in the same change as the behaviour.

## 13. Acceptance criteria

Bare `/worktree` opens a worktree manager for the current project; the box lists, filters and switches; `/worktree ` offers one row per worktree; `/worktree <name>` switches; an unknown name is a typed notice; no deep link remains; no affordance is shown that does not work; the guard handles the source; the catalog version is bumped; the live receipt exists.

## 14. Stop conditions

Stop and report rather than improvise when:

- **ADR-0077 is not accepted.** Do not implement the schema change on a proposed ADR.
- the owner requires switching to **retarget the current session's workspace** rather than launch. There is no request for it, it crosses the writer fence and the durable run store, and it is decision D1 — a separate decision, not an implementation detail.
- a worktree named `new` exists or the daemon's minting rule permits one: the subcommand would shadow it, so the naming rule needs its own decision before M005.
- the picker cannot reuse the existing loader without a second list being introduced.
- `open_workspace_dashboard_inner`'s remaining callers cannot keep compiling without M003 also moving — the two milestones must not both edit that call.

## 15. Closure evidence required

- The catalog, guard, resolver and picker tests; the absence assertion for the deep link; the live receipt.
- A statement of what the dashboard's worktree section still holds, or that the picker absorbed it.
- Closure record at `plans/closure/command-surface-projects-and-worktree-corrective/004-status.md`.

## 16. Handoff notes

- Baseline `524bccff8`; re-check at handoff.
- M005 and M006 both build on this milestone's picker and argument source; neither may start before it lands.
- Decision D3 applies: the project surface keeps its worktree sections until this milestone can absorb them.
- No code was changed while writing this plan.
