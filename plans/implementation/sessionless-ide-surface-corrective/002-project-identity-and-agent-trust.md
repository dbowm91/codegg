# Sessionless IDE Surface Milestone 002 — Project identity and agent trust

Status: blocked — hard dependency on S001 (the on-demand session seam of ADR-0085)
Repository baseline: `f930830ae` on `feat/auto-20261128-eff72923`

Source roadmap: `plans/subsystems/sessionless-ide-surface-corrective-addendum.md#7-milestones`
Long-term requirements: `plans/000-long-term-specification.md`, `plans/001-terminology-and-domain-model.md`
Applicable ADRs: `plans/adrs/ADR-0086-project-agent-trust-is-a-directory-grant.md`,
`plans/adrs/ADR-0085-actions-bind-a-session-on-demand.md`
Primary class: capability + invariant

## 1. Objective (one bounded outcome)

A launch directory always resolves to a project before the first frame, a visible Terminal panel has
a live shell on that frame, and the only thing an unanswered or refused trust prompt withholds is the
agent — never the editor, terminal, files, panels or session list.

## 2. Why this milestone is ready

- Registration already creates on a miss: `WorkspaceRegistry::get_or_register` and
  `ProjectCatalog::register_local_project` (`INSERT INTO logical_project ...`) are reached from
  `App::bootstrap_launch_project_context` on every launch.
- The panel loader already exists: `load_visible_panel` starts the default shell for a visible
  Terminal panel with no live view; it is simply not called before the first render.
- A durable per-checkout store already exists: `worktree_preference (project_id, worktree_id, key,
  value, revision, updated_at)` with a key validator and compare-and-set
  (`crates/codegg-core/src/storage/worktree_preference.rs`).
- ADR-0085 defines the seam where the trust decision is enforced.

## 3. Current implementation evidence

- `crates/codegg-cli/src/main.rs` — `main` calls `App::bootstrap_launch_project_context`; a comment
  states the daemon resolves the directory "by catalog lookup only — it never registers on a miss",
  which the called handlers contradict.
- `crates/codegg-tui/src/app/mod.rs` — `bootstrap_launch_project_context`'s doc comment repeats that
  claim; `ensure_bound_project_context` sends `WorkspaceRegister` then `ProjectRegister`.
- `crates/codegg-tui/src/commands/panels.rs` — `load_visible_panel` is called only from
  `select_panel`, `focus_panel`, `focus_panel_at`, `move_manager_panel` and the cycle paths.
- `crates/codegg-tui/src/runtime/event_loop.rs` — the loop starts with `needs_render = true` and
  reaches `render_app` before the `tokio::select!` drain, so manifest restore lands after frame one.
- `crates/codegg-tui/src/panels/terminal.rs` — with no handle the panel paints
  " no terminal attached to this workspace".
- `crates/codegg-core/src/project_catalog.rs` — `ProjectCatalogRecord` has no trust or permission
  field; `register_local_project` supplies none.
- Confirmed rendered "workspace" copy: `SidePanelId::label` ("Workspace"), `SidePanelId::title`
  ("WORKSPACE"), the terminal placeholder, and `full_header_lines` ("workspace: {id}"). The
  exhaustive count is UNCONFIRMED and the sweep in WP-F must establish it.

## 4. Invariants that must not regress

- A project row exists for the launch directory before any surface paints.
- The terminal is a project surface: it must work under an unanswered or denied grant.
- Trust defaults to the most restrictive state and never inherits `denied`.
- Inheritance resolves the repository family from the common git directory, never a path prefix.
- Every non-agent surface keeps working while agents are blocked.
- Durable and wire identifiers keep `workspace`; only rendered copy says "project".

## 5. Scope

In: startup preparation ordering, the terminal loader call, the trust grant and its resolution, the
startup trust box, the enforcement points, rendered copy, and the bootstrap documentation correction.

Out: remote-system trust, per-tool permission changes, the approval system, renaming identifiers, and
any change to how a worktree is registered.

## 6. Required production changes

**Storage.** A dedicated typed grant: `agent_trust` with states `unanswered` (absent),
`allowed`, `denied`, keyed by canonical directory path and by nothing else. The project id is
deliberately **not** carried: a directory is the subject a human was shown and answered about, and a
second identity on the row can disagree with the directory the resolver matched (two worktrees of one
project share a project id and are exactly the two rows that must differ). Repository inheritance is
expressed through the shared git common directory instead, which is the only grouping the owner's
rule actually names.

The existing `worktree_preference` store is **not** the home for this. Its key is
`(project_id, worktree_id, key)` where `worktree_id` is "the managed checkout identity, or empty for
the primary checkout" (`crates/codegg-core/src/storage/worktree_preference.rs`), so it cannot
distinguish two directories inside one project and a never-seen directory has no managed checkout
identity at all — exactly the case this grant must answer. The grant must be readable with no
session, additive (no backfill), and fail closed when unresolved.

**Core.** A resolver: canonical directory → grant, applying allow-only inheritance from the
repository family (common git directory). Typed, bounded, no session required.

**Runtime/frontend.** Startup preparation calls `load_visible_panel` after the active tab's workspace
binding is settled and before the first `render_app`; the trust box is mounted from the resolved
grant; the enforcement points consult the resolver.

**Documentation.** `architecture/tui.md` (terminal first paint; the trust box), `architecture/workspace.md`
(project registration creates on a miss), `docs/tui.md` (the prompt, what it withholds).

## 7. Ordered work packages

**WP-A — terminal on frame one.** Add the startup panel preparation call before the first render, and
make the empty state unreachable on a launch. Two cases must both be handled honestly:

1. The core client is already attached when startup preparation runs: the create is issued and the
   shell lands; the panel paints a shell or its attach progress.
2. The client is not yet attached: the panel must not paint "no terminal attached to this workspace".
   It paints a starting state and the create completes as soon as the client attaches, because the
   preparation is also re-run on client attachment.

Acceptance: a test asserts that startup preparation issues a create for a visible Terminal panel with
no view (`terminal_panel_spawn` set); a test asserts the placeholder is not painted before the client
attaches; a render test asserts the launch copy is a starting state, not an absence; the live receipt
shows a prompt on the first launch in a never-seen directory.

**WP-B — correct the record.** Fix the "lookup only" comment in `main.rs` and the doc comment on
`bootstrap_launch_project_context`, and state registration-on-first-use in `architecture/workspace.md`.
Acceptance: no source comment claims lookup-only; the architecture doc states the insert.

**WP-C — the grant and its resolver.** Storage plus resolver with inheritance. Acceptance: unit tests
for absent → unanswered; deny → denied; allow → allowed; inheritance allowed-only; sibling outside the
family asks; unresolvable family fails closed.

**WP-D — the trust box.** Mounted when the resolved state is `unanswered`; on `denied` it says the
directory was previously blocked and offers allow. Acceptance: render tests for both wordings; a test
that answering "no" leaves the terminal and the panel surfaces working.

**WP-E — enforcement at one boundary, not four.** Enforce where a turn is admitted, in the daemon:
`src/core/daemon_turns.rs`, the `TurnSubmit` handler. That one boundary already carries the ordinary
turn, the delegated subagent run, the scheduled agent turn and the resumed continuation — every one of
them arrives as a submit. A frontend-side check would cover the first of those, be bypassed by any
other frontend, and miss the scheduler entirely; four separate checks would be four places to forget.
The refusal is typed, names the directory, and says agents are not permitted there; the terminal,
editor, files and chat stay unaffected. Acceptance: one test per entry path — ordinary turn, subagent
spawn, scheduled turn, resumed continuation — proving no agent run starts under `denied` or
`unanswered`, a test that the same paths run under `allowed`, and a test that a non-agent surface is
unaffected by a denial.

**WP-D must land no later than WP-E.** Refusing turns in a never-seen directory with no way to answer
the prompt would make that directory unusable for agents permanently, which is the exact defect this
milestone exists to remove, inverted. Enforcement without the box is a regression, not a partial
feature.

**WP-F — project vocabulary.** Establish the exhaustive rendered-copy inventory, replace "workspace"
with "project" in it, and update every test that pins those strings. Acceptance: the inventory is
recorded in the closure record; the render corpus is updated deliberately, with old and new values
quoted.

## 8. Failure, cancellation, restart, contention semantics

- Bootstrap registration fails: the launch continues with whatever identity resolved, the failure is
  logged (not toasted), and no surface is gated on it.
- The trust resolver cannot read storage: treated as `unanswered` (fail closed) and the box appears.
- The user dismisses the box without answering: the state stays `unanswered`, so agents stay blocked
  and the box returns on the next launch.
- The shell fails to start: the panel reports the shell failure, not a missing attachment.

## 9. Compatibility and migration

The grant is additive with `unanswered` as the absent value, so no backfill. Existing projects become
`unanswered` and will prompt once — intended. No protocol change unless the resolver must be
daemon-side, in which case the request is additive and optional.

## 10. Required tests

- Unit: resolver states and inheritance; enforcement at each path; startup preparation ordering.
- Render: the trust box in both wordings; the terminal placeholder unreachable; the project copy.
- Integration: `interactive_process_attach_resume` for the terminal path.
- Live: a never-seen directory, isolated home.

## 11. Required verification commands

```bash
cargo fmt
cargo check -p codegg-tui -p codegg-core -p codegg-cli
cargo test -p codegg-core --lib -- agent_trust
cargo test -p codegg-tui --lib -- launch_project
cargo test -p codegg-tui --test tui_render -- tui_terminal_absence
cargo test -p codegg-tui --test interactive_process_attach_resume -- tui_terminal_workspace_routing
python3 scripts/check_toast_disposition.py
```

`scripts/verify.sh full` is **not** run in this milestone, on the owner's instruction.

## 12. Documentation updates

`architecture/workspace.md`, `architecture/tui.md`, `docs/tui.md`, and the corrected source comments.

## 13. Acceptance criteria (externally observable)

1. Launching in a never-seen directory shows a live shell in the Terminal panel on the first frame.
2. The trust box appears once; "no" leaves the editor, files, terminal and panels fully working.
3. Relaunching a blocked directory shows the box stating it was previously blocked.
4. A new worktree of an allowed directory does not ask.
5. No rendered surface says "workspace" where it means the project.
6. A live `tui-test` receipt proves 1–3 in an isolated home.

## 14. Stop conditions

Report rather than improvise if: the grant cannot be read without a session; the repository family
cannot be resolved without a git call the resolver may not make; the terminal cannot be started before
the first frame because the core client is not yet attached; or a copy change would require renaming a
durable identifier.

## 15. Closure evidence required

The inventory of rendered copy with old and new values, the resolver test matrix, the enforcement
matrix, the ordering test, and the live receipt path.

## 16. Handoff notes

WP-A and WP-B are independent. WP-C → WP-D → WP-E are sequential. WP-F can run in parallel with C–E
because it touches copy and its tests only.
