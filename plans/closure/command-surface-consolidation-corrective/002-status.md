# Command Surface Consolidation M002 — Status

Status: **blocked** on two recorded forms. Twenty-four of the milestone's twenty-six scope
forms now have an executed disposition; `chat_send` and `start_turn` cannot be given one
without a decision this milestone has no authority to make.

Source implementation plan:
`plans/implementation/command-surface-consolidation-corrective/002-classification-and-ownership.md`

Source roadmap: `plans/subsystems/command-surface-consolidation-corrective-addendum.md` §7 M002.

Repository baseline reviewed: `cf2edc632`. Work landed in `1bc924735` (WP1) and this change
(WP2, WP3, WP4, WP5).

## 1. Executive finding

The milestone's question is "which arm does this handler fit", and reading the handlers
overturned three of the plan's eight daemon-serve assignments. Five forms the plan named for
`command.execute` are served and proved; `/new` is not a daemon effect at all and is
reclassified; `/chat-send` and `/start` cannot be expressed by the request the plan named
them. The 26-form scope reaches: **16 reclassified, 5 served, 3 M007 gaps kept, 2 blocked**.

## 2. Per-form disposition

### 2.1 Served by the daemon (5, this change)

Each gained an effect-table row keyed `(command_id, form)` in `build_inner_request`, an
`EFFECT_TABLE` entry, and its exemption was removed. Catalog form `kind` and descriptor
`capability` needed no change: every one already declared `DaemonEffect` with
`CommandCapability::CommandExecute`, which is exactly why an unserved row was a false claim.

| Form | Request it now builds | Evidence |
|---|---|---|
| `sandbox` | `SandboxProfileSet` | profile in the first token, `expected_revision` in the optional second — the same checked-write shape as `network` |
| `loop` | `ScheduleCreate` | `crate::background_task_migration::loop_schedule_spec` |
| `skill_promote` | `SkillPromotion` action `begin` | `dispatch_skill_promote` sends exactly this DTO |
| `skill_proposals` | `SkillPromotion` action `list` | `dispatch_skill_proposals` |
| `skill_proposal` | `SkillPromotion` action `preview`/`publish`/`reject` | `dispatch_skill_proposal` reads the same `publish <id> <scope>` / `reject <id>` / bare-`<id>` grammar |

`/loop` needed one supporting change beyond the row. The spec (interval kind, subagent job,
`build` agent, skip-if-running, run-once-now) already existed twice — in the TUI's private
`durable_schedule_spec` and in `background_task_migration`'s legacy migration. A third copy
in the daemon row would have been a new source of truth, so the policy moved to
`crate::background_task_migration::loop_schedule_spec` and the TUI function now delegates to
it. `crates/codegg-tui` depends on the root package, so both callers reach one definition.

Tests: `the_promotion_rows_name_the_action_the_form_means`,
`the_loop_row_schedules_an_interval_job_on_the_callers_session`,
`the_sandbox_row_carries_the_profile_and_the_revision`, plus the existing closed-table and
every-row-builds tests, which now cover 81 rows.

### 2.2 Reclassified to `FrontendEffect` (16)

Fifteen landed in `1bc924735` (WP1); `new` lands here.

| Form | Action | Why |
|---|---|---|
| `agent_select`, `agents`×5, `habits`, `import`, `plan`, `research_open`, `research_runs`, `research_show`, `search`, `terminal`, `tests` | `SelectAgent`, `OpenAgentsDialog`, `ShowHabits`, `OpenImportDialog`, `ShowPlan`, `OpenResearchRun`, `ShowResearchRuns`, `ShowResearchSection`, `SearchTranscript`, `OpenTerminal` (`ProcessLaunching`), `ShowTestState` | see `1bc924735` |
| `new` | `BeginDraftSession` (`NonMutating`) | see §3.1 |

### 2.3 M007 gaps kept (3)

`doctor`, `habit_dismiss`, `research` keep `unserved_form` with owner `M007`. Each handler
does daemon work and no `Doctor*`, `Habit*` or `Research*` request exists. Not reclassified,
per plan §6 and the addendum's `FrontendEffect` rationale.

### 2.4 Blocked (2)

| Form | Why no arm fits |
|---|---|
| `chat_send` | Plan §6 anticipated this and left it to evidence. Two facts decide it. **(a)** A row returns **one** `CoreRequest`, and sending is ensure-then-send — two. The addendum's carrier check reasoned that `ChatChannelEnsure` exists, so the daemon can resolve the channel itself; it can, but not from inside an effect-table row, and both escapes the addendum allows are out of this milestone's scope (a composed request is a protocol addition M007 owns; making the `ChatSend` handler ensure-then-send is a daemon behaviour change outside plan §5). **(b)** The channel a user is looking at is frontend state: `start_chat_send` reads `active_channel_for(app, &project_id)` from the TUI's cached chat state. Owner **`M007`**, which is what plan §6 prescribes for a `/chat-send` that fails WP2: the missing request is a protocol addition, and M007 is the only milestone that adds variants. |
| `start_turn` | `turn_control::start` sends **no request at all**. It clears `stopped_turn`, clears the pending stop, and then either begins a draft session or fills the composer with `START_PROMPT` and calls `send_prompt` — preferring the draft the user typed while stopped. `SessionPromptSubmit` would need that draft text, which is composer state and absent from `CommandContext`, and it would lose the frontend state reset. Reclassification is barred by plan §14: the handler submits a turn, and `FrontendActionDisposition` admits no mutating action. |

## 3. Recorded deviations — the plan was wrong on primary evidence

### 3.1 `/new` → `SessionCreate` would resurrect eager creation

Plan §6 says `/new` → `SessionCreate` "(the daemon resolves the directory from its trusted
workspace-root authority)". Two things are wrong with that.

- `SessionCreate` carries `directory: String` as a **required** field. `CommandContext` carries
  `project_id`, `workspace_id`, `session_id`, `turn_id`, `argument` and `authority` — no root.
  Serving it would have meant inventing a context field or a placeholder path.
- More importantly, `/new` does not create a session. `dispatch_new` → `App::new_session` →
  `begin_draft_session`, whose contract reads "It writes no durable row: the tab keeps its
  project and workspace binding, and the first prompt creates the session through the lazy
  path. This is the M005 reversal of eager creation, which wrote an empty 'Untitled' row on
  every launch." Serving `SessionCreate` would have restored precisely the defect M005 removed.

Disposition: `FrontendEffect` / `BeginDraftSession` / `NonMutating`, which is what the handler
actually does. `begin_draft_session` calls `invalidate_pending_session_submit(false)`, whose own
contract says the daemon request is deliberately *not* undone, so no durable state moves.

### 3.2 `/start` → `SessionPromptSubmit` cannot carry the handler's effect

Covered in §2.4. The plan's premise — that the handler submits a prompt — is true; the premise
that a `CommandContext` can supply the text is false, and the text is deliberately the user's
draft rather than a constant.

### 3.3 WP2's acceptance phrase "from `CommandContext` alone" was doing real work

It is not a formality. It is the test that separates "the daemon can perform this" from "the
frontend must tell the daemon something only it knows". Three of the eight failed it, and the
plan treated the phrase as satisfied in advance.

## 4. Acceptance criteria, item by item

| Criterion (plan §13) | State |
|---|---|
| 1. Every one of the 26 scope forms is served, reclassified, or a named M007 gap | **not met** — 2 forms are blocked (§2.4) |
| 2. `unserved_form` exemptions owned by M002 number exactly the recorded gaps, and no other milestone's count moved | **not met** — M002 holds 1, and it is not an M007 gap. M003 19 / M004 16 / M005 7 are unchanged; M007 moved 3 → 4 because plan §6 assigns a failing `/chat-send` to it |
| 3. The census reports the same unserved total minus the forms this milestone served, and the guard is clean with its self-test passing | met — unserved fell 49 → 28 (15 WP1 reclassifications, `/new` reclassified in WP2, 5 serves), guard clean, 15 self-test defect classes rejected |
| 4. No protocol variant was added and no row was deleted | met — `git diff` over `crates/codegg-protocol` is empty; no effect-table row was removed |
| 5. `scripts/verify.sh quick` green | see §6 |

## 5. Catalog version and counts

Version 5 → 6, once for the milestone as WP5 requires. The bump belongs to M002's catalog
change, which is the sixteen reclassifications; it lands here rather than with `1bc924735`
because WP5 sequences it last.

Current: **159 commands, 165 forms, 109 daemon-effect, 56 frontend-effect**, 81 effect-table
rows. `scripts/command_surface_census.py` reports 28 unserved daemon-effect forms and 159
catalog ids, agreeing with the catalog.

Two pre-existing count assertions were stale before this milestone and were corrected, not
relaxed: `tests/core_daemon/command_catalog_m007d.inc` pinned 161/167/125/42 after `e48908cc1`
retired `projects` and `workspaces` (landed as `7c937eb3a`), and
`crates/codegg-tui/src/command_route_tests.rs` pinned 40 frontend forms. Both now pin the
current numbers and both count from the catalog rather than from a second list.

## 6. Verification

**Pending.** This record is written before the local gate result is known; the parent session
owns `scripts/verify.sh quick`. Focused evidence already observed:
`cargo test -p codegg --lib daemon_commands` 23 passed;
`cargo test -p codegg-core --lib command_catalog` 5 passed;
`cargo test -p codegg-tui -- command_route` 31 passed;
`cargo test -p codegg --test core_daemon -- command_catalog_m007d` 12 passed;
`check_command_catalog_ownership.py`, `check_frontend_action_set.py`,
`check_test_assertion_quality.py`, `check_test_duplication.py` and
`check_comment_budget.py` all exit 0. Hosted CI was not run for this worktree, so even a green
local gate is local evidence.

## 7. Why this milestone does not close

Criterion 1 and 2 are unmet, and neither is an arithmetic disagreement: each needs a decision
outside the milestone's authority.

1. **`chat_send`** moved to **M007** as plan §6 directs: it needs a request that composes
   ensure-then-send, which is a protocol addition. The addendum's carrier check already allows
   leaving it a route gap rather than fabricating a channel id.
2. **`start_turn`** needs a frontend-action disposition that admits submitting a turn, or a
   decision that `/start` is not a `DaemonEffect` at all and belongs outside the command
   catalog's effect model.

Recording either as "served" would make the catalog claim something the daemon cannot do,
which is the defect this workstream exists to remove.

## 6. The owner's disposition for `start_turn` (2026-11-29)

**Decision: serve `/start` as a daemon effect.** This supersedes §2.4 and §3.2 for this form.

The two facts that made the form look unserveable are both true and neither blocks it:

- The draft text is composer state, so it cannot be *discovered* by the daemon — but it can be
  **carried**: `CommandContext.argument` is the form's argument, and the TUI can put the draft
  there. The argument is the payload channel the effect table already uses (the turn id travels
  as `stop`'s argument the same way), so the draft needs no new field.
- `SessionPromptSubmit` cannot carry the handler's effect, but it is the wrong carrier for a
  different reason than the one recorded above: `resolve_prompt_submit_composition`
  (`src/core/daemon_turns.rs:3079`) builds `messages` as the single user prompt, and its own doc
  comment says the client owns no history to replay. `/start` means *carry on after a stopped
  turn*, so the turn's context is the whole point: a carrier that sends only
  "Continue where you left off." with no transcript is not a carry-on. The daemon owns the
  transcript — `MessageStore::list` is how `SessionMessagesLoad` already reads it
  (`src/core/daemon_sessions.rs:266-288`) — so the daemon can and must compose it.

### 6.1 The design the implementation must satisfy

- **No new protocol variant and no new `CoreRequest` family** (plan §4 invariant 1). The
  multi-step effect is a daemon-internal `CommandEffect` variant, the `Research` / `ChatSend`
  precedent M007 already established.
- The TUI keeps its local guards — `stopped_turn`, `SessionStatus::Working`, and the
  no-session case that begins a new session — and the *effect* goes through `send_command`,
  the `/stop` pattern at `crates/codegg-tui/src/commands/turn_control.rs:91-114`.
- The draft travels as `CommandContext.argument`; the TUI still adds the user message to its own
  transcript, because `send_prompt` owned that and the daemon's turn does not write the UI's
  transcript.
- The daemon composes the turn from **its own** state: the model and the agents from the durable
  session selection (reusing `resolve_prompt_submit_composition`'s resolution and validation),
  and the context from the session's stored transcript plus the draft as the final user message.
  `TurnRunInput` (`src/agent/turn_runtime.rs:106`) has no prompt field, so the provider context
  must carry the draft itself — the same shape the TUI produces, where `send_prompt` adds the
  user message to the transcript *before* `build_provider_context` reads it
  (`crates/codegg-tui/src/app/prompt_turn.rs:325` then `:355`).
- The row, the `EFFECT_TABLE` entry and the removal of the `start_turn` exemption from
  `docs/command-surface-exemptions.toml` land **in the same change**: the guard rejects a stale
  exemption as firmly as a missing one.
- `catalog_version` does not move — the catalog's text does not change.

### 6.2 Acceptance criteria

| Criterion | State |
|---|---|
| The `("start_turn", "")` row builds the effect and the effect table stays closed in both directions | **met** — `build_inner_request` answers `("start_turn", "")` with the new `CommandEffect::StartTurn`, refusing a missing session (`NeedsSession`) and an empty draft (`UnreadableArgument`) first; the effect table gained the row, and `every_row_builds` and `the_effect_table_is_closed` cover it in both directions. |
| The daemon's composed turn carries the stored transcript plus the draft as its last user message | **met** — `dispatch_start_turn_effect` reads the durable transcript through `MessageStore::list` and composes the replayed history followed by the draft. The draft is the **last** user message, which is what `AgentLoop::latest_user_prompt` reads, and the durable write covers only this turn's prompt and events, so the replayed history is context and is never stored twice. `start_turn_composes_persisted_history_before_the_draft` pins the order and the shape. **The dispatch is covered end to end as well**: `the_start_command_is_dispatched_into_a_turn_admission` runs a real `command.execute` against a daemon with a bound session and a pinned selection, and asserts that the effect ends in a durable `TurnAdmissionReceipt` and a published `TurnStarted`. A composition test alone would not prove the effect is ever sent, and this is the difference between a row that builds a request and a command that runs. |
| The TUI's `/start` sends `command.execute` for `start_turn` with the draft as the argument, keeping its local guards | **met** — `turn_control::start` keeps the `stopped_turn`, `SessionStatus::Working` and no-session guards, sends the draft as the command's argument through `send_command` (the `/stop` pattern), and still adds the user's message to the view's own transcript. `the_start_command_carries_the_draft_as_its_argument` and `the_start_command_refuses_a_session_that_is_not_stopped` pin both halves. |
| The `start_turn` exemption is gone and the census reports no unserved daemon effect form | **met** — `docs/command-surface-exemptions.toml` carries no entry, and the census reports `unserved_daemon_effect_forms=0` (was 1), with effect rows 85 → 86 over 45 ids. Catalog ids, composer rows and catalog version are unchanged. |
| `scripts/check_command_catalog_ownership.py` and its `--self-test` pass | **met** — the guard reports "command catalog ownership: clean" on the tree, and its `--self-test` still rejects an injected defect. |
| Hosted CI is green | **met** — three runs. `46353288206` at head `4577b041f`: 18001 tests run, 18001 passed (1 leaky, 13 skipped). `46364325635` at head `1837a56bf`: **18004** run, 18004 passed. `46368854558` at head `79f783918`: **18005 tests run, 18005 passed** (1 leaky, 13 skipped) — the four added tests are the four this change brought, the last of them the dispatch-to-admission test. Clippy and every guard green in each. |

### 6.3 What the implementation changed, and one delta it could not carry

The route is now the daemon's, on the `Research` / `ChatSend` precedent: a daemon-internal
`CommandEffect` variant, no new protocol variant and no new `CoreRequest` family. The TUI's
`/start` keeps its local guards and its own copy of the transcript; the daemon composes the
turn from the **durable** selection (model and agents) and the **stored** transcript plus the
draft. The draft travels as `CommandContext.argument` — the payload channel the effect table
already uses, and the one `stop`'s turn id travels on.

**One behaviour delta, and it is a consequence of the decision rather than an accident of the
implementation: `/start` no longer carries the TUI's plan-mode flag.** The daemon has no
durable plan-mode state — `codegg-core` stores none, and every daemon-internal turn
(continuation, restart, the queue's own deliveries) already submits with `plan_mode: false`.
Since the daemon owns the effect, the turn it composes is a normal turn. A user who stopped a
plan-mode turn and pressed `/start` now carries on acting rather than planning. The plan-mode
flag would need a durable home of its own, which is a schema change and a separate decision
from the one the owner took. **The owner confirmed this disposition on 2026-11-30:** keep
`plan_mode: false` and leave the delta on the record. Carrying the flag is not wanted unless a
durable plan-mode home is built first, which is a schema change and a separate piece of work.

**A second, smaller delta, in the same direction: the composer's recall no longer gains the
`/start` draft.** The recall bookkeeping lives inline in `send_prompt`
(`crates/codegg-tui/src/app/prompt_turn.rs:300-321`) and the daemon-effect route does not go
through it. For the common case this is an improvement rather than a loss — the default
continuation prompt ("Continue where you left off.") no longer lands in the Up/Down recall
list — and for the rarer case, a draft the user typed while the agent was stopped, the entry is
missing. Extracting the bookkeeping into a shared helper would keep both, at the cost of
touching the main prompt path for a recall entry; it is left as a recorded delta rather than
changed silently.

**One guard had to be repaired, and the repair is the point of the guard.** Serving the last
unserved form left `docs/command-surface-exemptions.toml` empty, and two of
`scripts/check_command_catalog_ownership.py`'s twenty injected-defect classes had been written
against the manifest's live contents: the B2 case edited the `route` line out of an existing
unserved-form entry, and the unknown-milestone case rewrote an existing `owner_milestone =
"M002"`. With the manifest empty, both raised `AssertionError` instead of injecting a defect —
the self-test had stopped biting and failed loudly only by accident. Both cases now **inject the
whole defect they need**: make one served form unserved, and exempt it with an entry that has
no `route` (B2) or a milestone that does not exist. A self-test that needs the repository to be
in one particular state stops proving anything the moment the repository moves on, which is
exactly what serving `/start` did.

All five implementation rows are now met, and `chat_send` stays owned by M007, which is itself
conditionally closed. This milestone is therefore **conditionally closed**: the tree is qualified
by hosted CI, and this record is the evidence rather than the claim.

**The Linux M004 auxiliary lane the push also triggered is red, and it is not this work.** It
failed on the same two steps — `M004 daemon-authorized PTY routing and descendant cleanup` and
`Constrained PTY route refuses before target under host userns policy` — and it has failed that
way on every run of this branch: `46319143832` (d05e24016), `46322236582` (dee5df306),
`46338308613` (16ad71991), `46364322110` (1837a56bf) and `46368846423` (79f783918), five
heads apart, as well as on
`feat/auto-20261126-cae46b00`. A lane that fails identically across four unrelated heads is a
lane failure, so it is recorded here rather than attributed to the change.
