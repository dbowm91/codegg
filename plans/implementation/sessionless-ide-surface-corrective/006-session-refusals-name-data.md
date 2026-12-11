# Sessionless IDE Surface Milestone 006 — Session refusals name data, not a session

Status: proposed
Repository baseline: `58a98df44` on `feat/auto-20261128-eff72923`

Source roadmap: `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` §2 (I1, I2), §7
Predecessor plan: `plans/implementation/sessionless-ide-surface-corrective/001-no-action-waits-for-a-session.md`
Predecessor record: `plans/closure/sessionless-ide-surface-corrective/001-status.md` — findings F2, F3, F4
Authorizing decision: `plans/adrs/ADR-0085-actions-bind-a-session-on-demand.md` (accepted 2026-12-10)
Primary class: invariant

## Status vocabulary

`proposed` is outside `plans/implementation/README.md`'s five-word vocabulary
(`ready for handoff | active | blocked | implemented | superseded`). It is the registry's word for
"exists but is not approved for execution", and seven implementation plans on this tree already carry
it. This plan is a corrective pass under an accepted ADR, so no architectural decision is open;
promotion to `ready for handoff` needs only the owner's word.

## 1. Objective (one bounded outcome)

No production surface refuses an action for want of a session, and the property is enforced by a
recorded disposition per emitting site rather than by a remembered list of sentences. The Goal panel
states the absence it already knows instead of reporting a load that will never finish.

## 2. Why this milestone is ready

- ADR-0085 is accepted and its seam exists: `crates/codegg-tui/src/commands/session_seam.rs`
  (`with_session`, `DeferredAction`, `SessionCreateRefusal`), and S005's listing rule is closed, so a
  seam-bound action session stays invisible until it holds content.
- The daemon contracts already carry what each action needs, which makes most of this plan deletions
  rather than new machinery:
  - `AssetRefreshRequestDto.session_id` is `Option<String>` (`crates/codegg-protocol/src/core.rs:245`)
    and `commands/project_init.rs:127` already issues `CoreRequest::AssetRefresh` with
    `session_id: None`. A sessionless refresh is a shipped daemon path with a live caller.
  - `RunRerun.session_id` is optional on the wire but the handler refuses `None`
    (`src/core/daemon_jobs.rs:782`, code `ineligible_authority_changed`). That action therefore binds
    a session on demand; it is a seam case, not a copy change.
  - `dispatch_sessions` opens `Dialog::Session` (`commands/sessions.rs:3222`), so a session-scoped
    verb with no session can open the chooser instead of printing advice about it.
- The refusal surface is already enumerable. `scripts/check_toast_disposition.py` proves that a closed
  set of emitting sites can be recorded, reviewed and gated, with a self-test that injects the defect.

## 3. Current implementation evidence

`scripts/check_no_session_named_refusals.py` passes on this tree. It matches nine hard-coded fragments
(`FORBIDDEN`) against production string literals. Seven production literals state the same refusal in
shapes the list does not contain, and the guard is silent about all seven:

| Site | Symbol | Copy (verbatim) | What the action actually needs |
|---|---|---|---|
| `commands/agents.rs:56` | `refresh_assets_for_session` | `Cannot refresh assets without an attached session` | A project and workspace scope; the refresh DTO already accepts `session_id: None` |
| `commands/run_rerun.rs:17` | `start_run_rerun` | `A bound session is required to rerun this run` | A bound session, which the seam can mint and carry |
| `commands/shell.rs:535` | `handle_shell_include` | `Choose an existing conversation before promoting shell output; it remains private until then` | The run id and the seam, exactly as `submit_shell_ask` already does |
| `commands/shell.rs:983` | `submit_shell_ask_standalone` | `Cannot submit shell question without a session connection; evidence remains in the composer` | A connected transport; the copy names the wrong missing thing |
| `commands/sessions.rs:3249` | `dispatch_share` | `Choose an existing session in /sessions to share` | The session chooser, which the key can open |
| `commands/sessions.rs:3260` | `dispatch_unshare` | `Choose an existing session in /sessions before unsharing` | The session chooser |
| `commands/sessions.rs:3281` | `dispatch_export` | `Choose an existing session in /sessions before exporting` | The session chooser |

The predecessor record's disposition table already knew about two of these and judged them
acceptable: `handle_shell_include` was recorded as "the same fact, stated as a choice not yet made",
and `submit_shell_ask_standalone` was left as a transport fallback. The owner's criterion is stricter
than that judgement — "simply removing the text or error mode is not enough, it must actually
function" — so this plan revisits those two dispositions and leaves the rest of S001's table alone.

**Why the original verification did not catch it.**

- The guard's authority is a deny-list of sentences. A refusal reworded around a missing fragment is
  invisible to it by construction, and the seven above are exactly that.
- The S001 receipt did not exercise these sites. Its F4 says so in its own words: four refusals and
  the sessionless Control and Goal panels are "proved by unit tests, not by a frame".
- The suite asserted the guidance copy as intended behaviour. `session_choice_tests` in
  `commands/sessions.rs` pins "existing session" plus "/sessions" for share and export, and
  `lib.rs:350` and `commands/shell.rs:1956` pin "Choose an existing conversation". A test that
  asserts the refusal cannot report it.

**Also open from S001.**

- **F2** — the Goal panel host stays on `PlaceholderState::Loading`. Receipt `s001-goal-panel.svg`
  shows the panel body saying `No active goal` beside a host saying `Loading Goal… / It opens here
  when it arrives.` The manager already has `PlaceholderState::Empty(&'static str)`, whose doc says
  it is "the honest answer that there is nothing to show within this named scope".
- **F3** — the receipt's ladders are the fallback set because the stub publishes no capability
  catalog. This plan does not re-open that: it is a property of the stub, not of the surface.
- **F4** — the sites that were never frame-proven are this plan's receipt scope.

## 4. Invariants that must not regress

- A refusal names missing **data** or a missing **permission**, never a missing session
  (roadmap I1/I2).
- A seam-bound action keeps the seam's existing properties: one coalesced create, a bounded queue,
  actions drained in order, and the S005 listing rule untouched.
- The refusal disposition manifest may only shrink: a removal is a tombstone whose rule records
  which surface states the condition now.
- One authority. The new manifest owns the disposition of every refusal literal; the guard reads it
  and the fragment list is deleted rather than extended, so there is no second, weaker opinion.
- A transport refusal stays a refusal and names the transport. A disconnected channel is a real
  inability to act, and the honest answer names it.
- Test changes are deliberate: the three tests that pin guidance copy are rewritten to assert the
  functioning path, never deleted to make the guard green.

## 5. Scope

**In:** the seven literals above; their callers and tests; one refusal disposition manifest and the
rewrite of `scripts/check_no_session_named_refusals.py` to read it; the Goal panel's placeholder
state; tui-test receipts for the paths F4 listed.

**Out:** the daemon's per-form `NeedsSession` answers for non-LSP forms (they are contract, and the
seam consumes them); the project-tab refusals (milestone 007); the toast corpus audit and
cross-session delivery (milestone 003); any wire change (`AssetRefreshRequestDto` and `RunRerun`
already carry what is needed); renaming `workspace` identifiers.

## 6. Required production changes

### Frontend

- `commands/agents.rs` — drop the session precondition from `refresh_assets_for_session`. Take the
  scope from `command_route::scope_for(app)` and the active project/workspace identities, exactly as
  `commands/project_init.rs` does, and send `session_id: None` for the internal trigger. The command
  trigger already routes through `command_execute(scope, "reload", ...)` and needs no session at all.
- `commands/run_rerun.rs` — when no session is bound, enqueue `DeferredAction::RerunRun {
  parent_run_id }` instead of refusing. The drained action sends `RunRerun` with the session the seam
  bound.
- `commands/session_seam.rs` — add `RerunRun` and `PromoteShellOutput { id, mode, question }` to
  `DeferredAction`, with the `run_deferred_action` arms. The queue bound stays `MAX_DEFERRED_ACTIONS`.
- `commands/shell.rs` — `handle_shell_include` routes through `with_session` carrying the run id;
  `submit_shell_ask_standalone` rewords to name the transport (`no daemon connection and no remote
  channel`) and keeps the evidence in the composer.
- `commands/sessions.rs` — `dispatch_share`, `dispatch_unshare` and `dispatch_export` call
  `dispatch_sessions(app)` when no session is bound, so the key opens the chooser. The chooser's own
  selection path is unchanged.
- `commands/panels.rs` and `panels/hosted.rs` — the Goal panel publishes
  `PlaceholderState::Empty("the current project has no goal")` when the goal read completed with no
  goal, instead of leaving `Loading`. `Loading` stays for a read that is actually in flight, and
  `Cannot` stays for a manager-level inability.

### Guard and manifest

- `docs/refusal-disposition.toml` — new contract manifest, schema version 1. One entry per refusal
  literal emitted by a closed constructor set, keyed by `path`, `symbol`, `subject` and `messages`.
  Dispositions: `binds-on-demand`, `data-state`, `authorization`, `transport`, `removed`.
- `scripts/check_no_session_named_refusals.py` — keep the path and the `--self-test` contract
  (`scripts/verify.sh:115-116` and `.github/workflows/ci.yml:188,191` keep working), replace the
  fragment list with the manifest. Fail on an unrecorded literal and on a stale entry. The
  `--self-test` gains one fixture per disposition, including a reworded refusal that the old fragment
  list missed.

### Documentation

- `architecture/tui.md` — the refusal rule beside the seam and notification sections: a refusal names
  data, a permission or a transport, and every refusal literal is recorded.
- `.opencode/skills/tui/SKILL.md` — one line pointing at the rule and the manifest.
- `AGENTS.md` — the guard table row names the manifest, and the guard list stays derived from
  `scripts/verify.sh`.

## 7. Ordered work packages

### WP-A — `/reload` is project-scoped

Intent: the refresh is a project fact; a session adds nothing.
Changes: `refresh_assets_for_session` loses its session branch; the internal trigger sends
`session_id: None`; the command trigger keeps `command_execute`.
Evidence: a unit test that `/reload` with no session issues `AssetRefresh` with the active scope and
`session_id: None`, and that the request is byte-identical to the one `project_init` sends.

### WP-B — `/rerun` binds on demand

Intent: a historical run names its own session; the frontend binds one and carries it.
Changes: `DeferredAction::RerunRun { parent_run_id }`; `start_run_rerun` enqueues instead of
refusing; the drained arm sends `RunRerun` with the new session id.
Evidence: a unit test that the action with no session enqueues and that the drained request carries
the bound id; the daemon's `ineligible_authority_changed` path is unchanged and still refuses a
genuinely unbound caller.

### WP-C — shell promotion binds; the standalone fallback names the transport

Intent: promotion needs a session, so it gets one; a disconnected transport gets its own sentence.
Changes: `handle_shell_include` routes through `with_session` with `PromoteShellOutput`;
`submit_shell_ask_standalone` copy names the connection.
Evidence: a unit test that promotion with no session enqueues and drains; a test that the standalone
literal contains no session or conversation noun; the existing `submit_shell_ask` seam test stays.

### WP-D — the session verbs open the chooser

Intent: the key functions; the user is not told to go somewhere.
Changes: `dispatch_share`, `dispatch_unshare`, `dispatch_export` call `dispatch_sessions` on the
no-session path.
Evidence: `session_choice_tests` rewritten to assert the dialog opens with no session, for all three
verbs.

### WP-E — the refusal disposition manifest and the guard

Intent: the class is impossible to ship quietly, not merely absent today.
Changes: the manifest, the rewritten guard, the self-test fixtures, the wiring unchanged.
Evidence: the guard fails on a new session-named literal and on a stale entry; each disposition has
a fixture; `python3 scripts/check_no_session_named_refusals.py` prints one line per recorded
disposition on `--report`.

### WP-F — the Goal panel states the absence

Intent: F2.
Changes: the goal read publishes `Empty` on a completed empty read.
Evidence: a unit test that the panel body reads `Nothing to show.` with the scope text, and that a
live read still shows `Loading`.

### WP-G — receipts

Intent: F3/F4 and the owner's "confirmed working" requirement.
Changes: tui-test frames from a fresh launch in a never-seen directory: `/reload`, `/rerun`,
`/share`, shell promotion, and the Goal panel.
Evidence: SVGs under `plans/closure/sessionless-ide-surface-corrective/receipts/` with the run
scripts and outputs under the work-order provenance directory; each frame names the command and the
absence of a session-named message.

## 8. Failure, cancellation, restart, contention semantics

- Seam queue full: the existing refusal names the queue bound, not a session. Unchanged.
- No core client or no command channel: the refusal names the channel. WP-C aligns the shell
  fallback with that rule.
- The user answers the trust box with **No** while an action is queued: the daemon already refuses at
  `TurnSubmit` (S002), so a queued action drains into that refusal and the queue clears; it does not
  strand.
- A seam-bound action whose session is created but then deleted before the drain: the drained action
  names the missing session as **data** (it no longer exists), which is permitted.
- Restart: `DeferredAction` is in-memory; a restart drops the queue, and the action is simply not
  taken. No durable queue is introduced.

## 9. Compatibility and migration

- No wire change. `AssetRefreshRequestDto` and `RunRerun` already carry optional session ids.
- The manifest is additive and machine-read; no user-facing configuration changes.
- The guard's name and wiring are preserved, so CI and `scripts/verify.sh` need no edit beyond the
  manifest's presence.

## 10. Required tests

- One focused test per work package, named for the behaviour rather than the function.
- `session_choice_tests` (share, unshare, export) rewritten.
- `lib.rs:350` and `commands/shell.rs:1956` assertions replaced with the functioning path.
- The guard's `--self-test`: one fixture per disposition, one reworded-refusal fixture, one stale
  entry fixture.
- A test that `AssetRefresh` with no session is accepted by the daemon path, mirroring
  `project_init`'s request shape.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib -- session
cargo test -p codegg-tui --lib -- shell
cargo test -p codegg-tui --lib -- rerun
python3 scripts/check_no_session_named_refusals.py
python3 scripts/check_no_session_named_refusals.py --self-test
python3 scripts/check_toast_disposition.py
python3 scripts/audit_legibility.py
scripts/verify.sh quick
```

The full family form applies only where a `tests/` family changes; there is no planned edit to one.
`scripts/verify.sh full` is not run in this work order.

## 12. Documentation updates

- `architecture/tui.md` — the refusal rule and the manifest's authority.
- `.opencode/skills/tui/SKILL.md` — the rule and the manifest path.
- `AGENTS.md` — the guard row.
- The roadmap's S006 row and the registry row, in the same commit as the plan.

## 13. Acceptance criteria (externally observable)

- No production literal contains a session or conversation noun on a refusal path. The five
  legitimate ones are recorded with a disposition that names data, a permission or a transport.
- `/reload`, `/rerun`, `/share`, `/unshare`, `/export` and shell promotion work immediately after a
  fresh launch with no session, each proved by a tui-test frame.
- The Goal panel shows an empty state, not a spinner, when the project has no goal.
- The guard fails on a reworded session refusal and on a stale manifest entry.
- `scripts/verify.sh quick` is green and `git status --short` shows only intended paths.

## 14. Stop conditions

- A site's action genuinely cannot proceed without a session **and** the seam cannot bind one
  (for example, a daemon contract that requires a session id the frontend cannot mint). Report it as
  a contract question; do not widen a wire type without an ADR.
- A receipt cannot be produced in an isolated home. Report the blocker and the exact run; do not
  substitute a unit test for the frame the owner asked for.
- The manifest's constructor set turns out not to cover a refusal surface (for example a dialog body
  built outside the enumerated constructors). Report the surface; do not silently narrow the class.

## 15. Closure evidence required

- The rewritten guard, its self-test output, and the manifest.
- One receipt per work package, with the run script and the frame's command line.
- A test-per-site list mapping each of the seven literals to the test that proves the action works.
- The closure record `plans/closure/sessionless-ide-surface-corrective/006-status.md`, with F2
  discharged and F3/F4 dispositioned.

## 16. Handoff notes

- Re-derive the seven literals before editing: this baseline is `58a98df44` and the tree moves.
  `python3 scripts/check_no_session_named_refusals.py --report` should be extended to print the
  constructor set, and the manifest is authoritative once it lands.
- Do the code changes before the manifest. A manifest that records a refusal as `binds-on-demand`
  before the binding exists would launder the defect it exists to catch.
- Do not touch `FormatterRule::extensions` or any other `extensions` field while editing the guard
  or the shell path; the LSP schema work is a different line.
- The three tests that pin guidance copy are listed in §3. Changing them is expected; deleting them
  is a stop condition.
