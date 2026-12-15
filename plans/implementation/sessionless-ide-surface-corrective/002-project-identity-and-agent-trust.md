# Sessionless IDE Surface Milestone 002 — Project identity and agent trust

Status: closed 2026-12-15 — closure record `plans/closure/sessionless-ide-surface-corrective/002-status.md`; production landed and receipted (`trust-*`, `trust2-*`, `probe-*`); S007 (the remaining acceptance condition) closed 2026-12-15; independent re-acceptance PASS on candidate HEAD `a7c1204cf`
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

## 17. Recorded decisions at implementation (2026-12-11)

**Enforcement point.** One gate: `CoreDaemon::handle_turns_request`'s `TurnSubmit` arm, opening the
arm. It runs before the turn-receipt lookup, the reasoning vocabulary and capability checks, the model
registry and provider resolution, and long before `refresh_runtime_assets`, the turn id, the
controller lease or `TurnStarted`. It sits *after* `bind_runtime_for_session`, which reads storage and
binds an in-memory runtime; it writes nothing durable.

A first placement put the gate after provider resolution, and a live receipt in a never-seen directory
proved that placement worthless: the directory was blocked, the provider was unconfigured, the
unresolvable provider answered `provider_not_found`, and the refusal never ran. **A gate behind any
other precondition is indistinguishable from no gate** — the other precondition reports its own reason
and the blocked directory is never consulted. Trust is the first decision, which is what
`a_blocked_directory_refuses_before_every_other_admission_check` pins: it carries a reasoning label
outside the enumerated vocabulary, so without the gate the turn is *admitted*, and with it the trust
code answers.

**Entry paths, as the code actually has them.** §7 named four. The real recursion points into that one
boundary are five, and the single gate covers all of them:

| §7 name | Real path | Covered by |
|---|---|---|
| ordinary turn | wire `CoreRequest::TurnSubmit` → `DaemonRequestFamily::Turns` | the gate |
| (frontend prompt submit) | `CoreRequest::SessionPromptSubmit` → `submit_prompt_with_human_shell_promotions` | the gate |
| delegated admission | `deliver_next_queued_prompt` (`daemon_queue_delivery.rs`) | the gate |
| resumed continuation | `submit_idle_continuation_turn` (`daemon_continuation.rs`) | the gate |
| ACP prompt | `session/prompt` recursion (`daemon_turns.rs`) | the gate |

A **delegated subagent run** never admits a turn of its own: it executes inside an already-admitted
parent turn's loop, so a refused directory stops it before it exists. The **scheduled agent turn**
(`AgentTurnExecutor`) admits nothing either — it materializes the session and leaves it "drivable via
`TurnSubmit`", which is this same boundary. A frontend check would have covered the first row and
missed the rest, which is why the plan put it in the daemon.

**Tests as landed** (root package lib, `core::daemon_turns::tests`):
`a_blocked_directory_refuses_the_ordinary_turn_before_the_agent_run`,
`an_unanswered_directory_refuses_the_ordinary_turn`,
`the_stored_grant_alone_decides_whether_the_turn_runs`,
`a_blocked_directory_refuses_a_session_prompt_submit`,
`a_linked_worktree_inherits_the_allowed_launch_directory`,
`a_blocked_directory_leaves_the_project_surfaces_working`.

**Fixture consequence.** `create_session` records `allowed` for its own directory, because admission
refuses an unanswered one; `create_session_at` records nothing, which is what the worktree inheritance
test needs. The pre-existing direct-submit, prompt-submit and queued-delivery tests are the `allowed`
control for three of the five paths.

**Ordering fact worth keeping.** A grant recorded *before* the checkout exists is stored with no
`git_common_dir`, so it grants nothing by inheritance. That is the real order for a user: the launch
directory is already a repository when they answer the box.

## 18. What the live receipts established, and what is still open (2026-12-11)

Receipts live outside the tree, under `screenshots/noactivesession/receipts/`: `trust-*` (two launches
in one never-seen directory) and `probe-*` (one launch, the row sampled every second).

**Proven on the real path.** A never-seen directory asks the trust box while the rest of the IDE paints
normally. Answering *No* closes it. The docked Terminal panel holds a live shell in that directory —
`pwd` returns the launch path — and the panel manager still opens, so the denial withholds only agents.
Relaunching in the same directory re-asks with "Agents were previously blocked in this directory.
Allow them now?", which proves the denial is durable. Answering *Yes* closes it.

**Open: the refusal's copy.** With agents denied the turn now stops before the provider — the status
turns `error` where the allowed control shows `agent_error: Provider '' not found` — but the row above
the composer stays empty, at full width, at every sample from t+1s to t+12s. Three facts narrow it:

- the allowed control proves that row is fed by a daemon-published `AppEvent::Error`, and that the
  submit completion alone does not fill it;
- a probe that tagged the refused message with a distinctive marker never rendered the marker, so the
  message does not reach that row even when the daemon publishes it — the loss is between the publish
  and the row, not in the wording;
- after the refused submit, later prompts also fail silently and the composer keeps the restored text,
  which is the shape of a blocked `pending_send` rather than a refused turn.

**The gate runs — that is now settled.** A refusal records
`agent trust refused the turn: the directory may not run agents` with the directory and session, and a
receipt caught it: `directory=/private/tmp/cgdl-proj-WwOkey`. So the daemon refuses, and the loss is
downstream of it. The denial is a warning rather than a toast on purpose — Goal 3 puts a fact like this
in the log, and the Logs panel reads that log.

**The frontend never states the refusal.** Neither the response nor the published event fills the row,
and the frontend's own `tracing` output is not observable in an isolated run, so the exact drop point is
still unknown. What is known: the daemon answers, the row stays blank for twenty seconds, and the
composer keeps the restored text.

**What now states the block.** The row above the composer derives it from the project's trust state
(`App::situational_facts`), so a blocked project says
`agents blocked in this project (allow in Agent access)`. Receipt `trust2-20261211T032105` proves it at
both moments that matter: immediately after answering No, and **on relaunch before any answer**, which
is what makes it a state rather than an echo of the last thing the user did. Answering Yes clears it.

**Resolved: the block was erased, not forgotten.** The row went blank after a refused submit, and the
earlier reading here — trust reset to `None` with no re-read — was wrong. The state was intact the
whole time; the row could not render it. `hint_line::fit_parts` returns an **empty** string when its
first part overflows the budget, and the situational row was built as one joined string whose first part
was the `✗` line: the refusal's ~150-column copy therefore erased the entire row, blocked-project
statement included. A probe (`TRUSTSTATE`) that also vanishes confirms the composition, not the state,
was at fault — the badge kept drawing while the row read as nothing.

The fix is composition. Each fact is its own `fit_parts` part and is bounded with
`wrap::ellipsize_to_width` first, so a narrow row shortens a fact rather than emptying the row; the
latched failure is pushed **after** the keys, because it is the one fact with another home (the
composer's `✗` glyph and the status strip) and has to be what a full row drops. Regression test
`app::turn_submit::tests::a_long_failure_cannot_erase_the_blocked_project`, verified to fail against
the pre-fix composition. Receipt `trust2-20261211T034627` is **16/16**, including the check that had
been failing.

## Source verification

2026-12-15 — rechecked for closure on candidate HEAD `a7c1204cf` (source identical to `3c5078a58`): `crates/codegg-core/src/project_agent_trust.rs` (`AgentTrustState`, `ProjectAgentTrustStore`), `crates/codegg-tui/src/commands/startup_panels.rs::prepare_startup_panels`, `crates/codegg-tui/src/commands/agent_trust.rs`, `crates/codegg-tui/src/components/dialogs/project_agent_trust.rs`, `src/core/daemon_turns.rs` trust gate and its 7 tests, `architecture/workspace.md` create-on-miss registration, the copy-inventory commits, the external `trust2-20261211T034627` verdict (16/16), and the `s002-final-verification` logs. Closure record: `plans/closure/sessionless-ide-surface-corrective/002-status.md`.
