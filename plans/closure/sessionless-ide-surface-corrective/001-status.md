# Sessionless IDE surface corrective Milestone S001 — Closure Status

Status: corrective pass complete — F1 (the listing rule) closed by S005 (`005-status.md`);
F2 (the Goal panel placeholder) discharged by S006 (`006-status.md`). The findings and
measurements below are retained as the historical 2026-12-11 review record.

Source implementation plan:

- `plans/implementation/sessionless-ide-surface-corrective/001-no-action-waits-for-a-session.md`

Source subsystem roadmap:

- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` §2 (I1, I2, C1, C2) and §7 (milestones)

Authorizing decisions:

- `plans/adrs/ADR-0085-actions-bind-a-session-on-demand.md` (accepted) — an action that needs a session
  binds one on demand; §4 rule 4 is the listing rule this record finds unimplemented
- `plans/adrs/ADR-0088-lsp-reads-are-project-scoped.md` (accepted) — the read, completion, server-status,
  control and workflow DTOs carry a project locator (packages G–L)

Repository baseline reviewed: `38f719150` (branch `feat/auto-20261128-eff72923`, 2026-12-11), working tree
clean. `cargo build -p codegg-cli --bin codegg` was re-run against that tree before the receipt, so the
frames below come from a binary built at the baseline, not before it.

Implementation commits or pull requests: local commits on that branch; **nothing is pushed**.

- `ca6f73c14` — the session-named-refusal guard, and two plan corrections from review.
- `a45b2501c` — one session seam, so a connection, Goal or Control panel just works.
- `0f45e938e` — WP-E: queue the remaining session-scoped actions instead of refusing.
- `67487d72b` — packages G–L: an LSP read resolves its project, not a session.
- `ba47fb998` — the editor's document open names the tab, and the guard can see it.
- this commit — the live receipt under `receipts/s001-*.svg` and this record.

## 1. Executive finding

S001's own acceptance set is met and it is provable on a screen. In two never-seen directories, with
a provider that serves a canned reply, the model picker lists its models before any session exists, a
prompt submitted on that empty view runs and is the thing that creates the session, and `/queue`,
`/stop`, `/share`, `/control` and the Goal panel each either act or state a *data* reason. The
session-named-refusal class is gone from production source and the guard that keeps it gone passes
its own self-test.

The milestone is not closed, for one reason that is not a documentation gap: **ADR-0085 §4 rule 4 —
the listing rule — is not implemented**, and the receipt shows it. In the second directory,
`/queue` on a sessionless view bound a session through the seam and opened an empty queue box, as
designed; `/sessions` then listed that session as `Untitled 0msgs`. The ADR says a
seam-created session "is listed only once it holds content (a turn, a queue entry, a goal, a share)",
that it "is not promoted into the list", and in §5 that the rule "keeps it invisible until it holds
something" — the mitigation that made on-demand creation acceptable to the owner in the first place.
Neither `codegg-core`'s session list queries nor `crates/codegg-tui/src/commands/sessions.rs` carries
any content filter, so nothing implements it.

That is a bounded corrective, not a redesign: the seam, its refusals and every converted site stand.
Marking this milestone closed would require asserting that the listing rule is out of S001's scope,
and the ADR it comes from says it is the consequence of the capability S001 shipped.

## 2. Requirement-to-evidence matrix

| Requirement | Source | Evidence | Verdict |
|---|---|---|---|
| 1. On a fresh install in a fresh directory, `/models` lists models with reasoning rows and no session sentence | plan §13.1 | `receipts/s001-start-sessionless.svg` (splash, no session id, 0 rows in `session` for that directory) then `receipts/s001-models.svg` (the dialog over that splash: `openai`, `claude-sonnet-4-20250514`, `✓ stub-local-model`, each with its ladder) | met |
| 2. Typing a prompt starts a turn; no refusal is shown | plan §13.2 | `receipts/s001-prompt-turn.svg` — `say hi` accepted on the same sessionless view, the turn completes, and the `session` table goes 0 → 1 row with 2 messages | met |
| 3. `/queue`, `/stop`, `/share`, `/control` and the Goal panel either act or report a non-session reason | plan §13.3 | `receipts/s001-queue-sessionless.svg` (sessionless: the box opens and the seam binds), `s001-share-sessionless.svg` (data reason), `s001-stop-sessionless.svg` (silent no-op, no refusal), `s001-queue.svg`, `s001-control.svg`, `s001-share.svg`, `s001-goal-panel.svg` (bound: each acts as today). The sessionless `/control` and Goal-panel deferral is asserted by the seam's tests, not framed — F4 | met |
| 4. No production source contains "no active session" | plan §13.4 | `python3 scripts/check_no_session_named_refusals.py` reports no session-named refusal in production source; `--self-test` proves the guard detects an injected production refusal and does not fire on a test assertion | met |
| 5. A live `tui-test` receipt shows 1–3 in an isolated home | plan §13.5 | the 13 frames under `plans/closure/sessionless-ide-surface-corrective/receipts/s001-*.svg`; receipt id `s001-sessionless-actions-20261211T1745` | met |
| I1 — no user-facing action is refused for want of a bound session | addendum §2 | the seven surface frames above; the guard's zero-site result | met |
| I2 — the string exists in no production source and reaches no rendered surface | addendum §2 | the guard, and every frame above (the only session-shaped sentence anywhere is `/share`'s "Choose an existing session in /sessions to share", which names the data to pick) | met |
| C1 — a model and reasoning level can be chosen before any session exists, and the choice is honoured | addendum §2 | first half: `s001-models.svg` on a sessionless view. Second half (the choice is honoured by the first session) is covered by WP-D's unit tests and is **not** re-proved live here — the receipt changed no selection | met in part (stated) |
| C2 — a prompt on a fresh install runs | addendum §2 | `s001-prompt-turn.svg`, and the `session` row it creates | met |
| Session listing stays meaningful: a bound session with no content is not listed | plan §4, ADR-0085 §4 rule 4 | `receipts/s001-sessions-list.svg` lists `▸Untitled 0msgs` for the session the seam had just bound | **not met** — finding F1 |
| A session created on demand is daemon-minted; the frontend never fabricates an id | plan §4 | `with_session` arms `CoreRequest::SessionCreate` and applies the daemon's completion; the receipt's two on-demand ids (`2f61bca1`, `63265a27`) are rows the daemon inserted, not ids the UI chose | met |
| No action becomes a silent no-op | plan §4 | each converted site either runs, defers and reports a typed reason, or is the recorded idle `/stop` no-op; the seam toasts on refusal and on a full deferred queue | met, with the idle-`/stop` carve-out recorded |

## 3. Production implementation evidence

### 3.1 The seam is `session_seam::with_session`, not the plan's working name

`crates/codegg-tui/src/commands/session_seam.rs` exports `with_session(app, DeferredAction) -> bool`.
A bound session runs the action immediately; otherwise the action joins a queue of at most
`MAX_DEFERRED_ACTIONS` (8) behind one coalesced create, and the queue is drained when the create
completes. `DeferredAction` has thirteen variants — `OpenConnectionSelection`, `OpenGoalPanel`,
`OpenControlPanel`, `OpenQueue`, `ConsolidateMemory`, `ListTasksLegacy`, `ScheduleTask`,
`SpawnSubagent`, `StopTurn`, `CompactSession`, `ApplyChangeReview`, `ControlCommand`,
`AskShellQuestion` — each carrying the arguments its command already parsed.

The refusal type is `SessionCreateRefusal`, and none of its four variants names a session:
`CoreClientUnavailable`, `ProjectTabUnavailable`, `ProjectContextUnavailable(String)`,
`CommandChannelUnavailable`. Those are the causes the old copy was standing in front of.

This is the plan's deviation to record: §6.2 calls the seam `ensure_action_session`. The landed seam
is a free function over `App` plus an action enum, and the registry row for S001 already says so.

### 3.2 The model picker's session state was deleted, not reworded

`CapabilityCatalogState` in `crates/codegg-tui/src/components/dialogs/model.rs` carries
`Unrequested`, `Loading`, `Failed` and `Loaded`. The `NoSession` variant and its copy are gone, and
`ladder_spans` renders the ladder from `reasoning_options(...)` for whichever of those states holds —
`"reasoning capabilities loading"`, `"unavailable"`, `"not loaded"` or `"not returned"`, and a
`fallback` set when the daemon published no capability. The session sentence is not one of the states,
so it cannot come back without adding a state.

### 3.3 The per-site disposition (plan §15's requirement)

`seam` = the action is queued behind one coalesced `SessionCreate` and runs, in the order asked,
when the session binds. "Receipt" names the frame that shows the converted behaviour, or the reason
the receipt cannot.

| Site | Said | Now | Receipt |
|---|---|---|---|
| `app/mod.rs::submit_prompt` | "No session is bound to this view; the prompt was not submitted" | prompt submission creates the session and carries the text | `s001-prompt-turn.svg` |
| `app/prompt_turn.rs` | "No session bound to the daemon connection; prompt was not submitted" | the same path reports the project route it could not resolve | `s001-prompt-turn.svg` |
| `commands/queue.rs::open_queue_box` | "No active session. Open one to use /queue." | seam | `s001-queue-sessionless.svg`, `s001-queue.svg` |
| `commands/panels.rs` (Goal and Control panel arms) | `PanelFill::Cannot("no active session")` | `seam` — `DeferredAction::OpenGoalPanel` and `OpenControlPanel`, asserted in the seam's tests | `s001-control.svg`, `s001-goal-panel.svg` show the bound panel; the sessionless deferral is test-only |
| `commands/control.rs::dispatch_control_command` | "No active session — open a session tab first" | seam, carrying the command's own arguments | `s001-control.svg` |
| `commands/turn_control.rs::stop` | "Cannot stop the agent: no session is bound" | seam; the idle case stays a silent no-op | `s001-stop-sessionless.svg`, `s001-stop.svg` |
| `commands/sessions.rs::dispatch_share` | "No active session to share" | data state: names the session list, because the object shared must already hold content | `s001-share-sessionless.svg`, `s001-share.svg` |
| `commands/sessions.rs::dispatch_unshare` | "No active session" | data state, as above | same code path as share |
| `commands/sessions.rs::dispatch_export` | "No active session" | data state, as above | same code path as share |
| `commands/change_review.rs::accept` | "applying this change requires an active session" | seam, carrying the preview generation | unit test; not in this receipt |
| `commands/compaction.rs::handle_compact_session` | nothing at all (a bare `return`) | seam — `/compact` before a session opens one and compacts | unit test; not in this receipt |
| `commands/memory.rs::start_memory_consolidate` | "No session is attached, so there is nothing to consolidate." | seam | unit test; not in this receipt |
| `commands/tasks.rs::start_list_tasks` | "Listing tasks requires an active session." | project-scoped Task view when a project is in scope, else seam | unit test; not in this receipt |
| `commands/tasks.rs::start_task_schedule` | "Scheduling a task requires an active session." | seam, carrying interval and message | unit test; not in this receipt |
| `commands/tasks.rs::handle_spawn_subagent` | "Spawning a subagent requires an active session." | seam, carrying agent name and prompt | unit test; not in this receipt |
| `commands/shell.rs::submit_shell_ask` | "Select a session before asking about shell output" | seam, carrying run id and question; the daemon check moved after it | unit test; not in this receipt |
| `commands/shell.rs::handle_shell_event` (auto-promotion) | "Shell output remains private because no session is bound…" | privacy fact, no missing-session sentence | rendered copy; not in this receipt |
| `commands/shell.rs::handle_shell_include` | "Select a session before promoting shell output…" | the same fact, stated as a choice not yet made | rendered copy; not in this receipt |
| `commands/shell.rs::submit_shell_ask_standalone` | "Select a session before asking…" | the same, and the draft stays in the composer | rendered copy; not in this receipt |
| `components/dialogs/model.rs` | a session sentence in the capability catalog state | **removed** — the `NoSession` state and its copy | `s001-models.svg` |

Not converted, with reason: `share`, `unshare` and `export` are the deliberate data-state
dispositions. Creating a session on demand and then sharing it would share an empty conversation,
which is a worse answer than saying which list to pick from; `s001-share-sessionless.svg` is that
answer on screen. The distinction is stable: `control`, `/queue`, `/stop`, `/compact` and task
scheduling act on a project's own state, while these three act on a conversation's content, and
content is what a new session does not have.

`ApplyRefusal::WorkspaceUnavailable` still says "requires an active workspace". That is S002 WP-F's
rendered copy, not this milestone's conversion.

### 3.4 The receipt

Two directories the tool had never seen (`probe-repo4`, `probe-repo5`), an isolated `HOME` and
`CODEGG_DAEMON_HOME`, 130×40, and `target/debug/codegg` built from `38f719150`. The provider is a
local OpenAI-wire stub: it serves `GET /v1/models` and an SSE `POST /v1/chat/completions` whose
content is fixed text. **The reply text is a label, not evidence** — what the frames prove is the
admission path, and the arbiter for "was a session bound" is the `session` table, read before and
after each action:

| Step | Frame | `session` rows for that directory |
|---|---|---|
| launch, no input | `s001-start-sessionless.svg` | 0 |
| `/models` | `s001-models.svg` | 0 |
| `say hi` | `s001-prompt-turn.svg` | 1, with 2 messages |
| launch, no input (second directory) | `s001-start-sessionless-b.svg` | 0 |
| `/share` | `s001-share-sessionless.svg` | 0 |
| `/stop` | `s001-stop-sessionless.svg` | 0 |
| `/queue` | `s001-queue-sessionless.svg` | 1, with 0 messages |
| `/sessions` | `s001-sessions-list.svg` | 1, and the list shows it as `Untitled 0msgs` |

The bound half of the set — `s001-queue.svg`, `s001-control.svg`, `s001-share.svg`, `s001-stop.svg`,
`s001-goal-panel.svg` — runs against the session the prompt created (`2f61bca1`), which is how the
"an existing bound session behaves exactly as today" invariant is checked rather than asserted.

Every frame was verified after capture by reading its embedded text, so no frame is being cited for a
sentence it does not contain.

## 4. Verification executed

Run at `38f719150` on 2026-12-11:

- `python3 scripts/check_no_session_named_refusals.py` — "no session-named refusal in production source", exit 0.
- `python3 scripts/check_no_session_named_refusals.py --self-test` — "self-test passed: a production refusal is detected, a test assertion is not", exit 0.
- `cargo test -p codegg-tui --lib session_seam` — 6 passed, 0 failed.
- `cargo test -p codegg-tui --lib commands` — 827 passed, 0 failed.
- `bash scripts/verify.sh guards plain` — 148 passed, 0 failed in 87.8 s.
- `cargo build -p codegg-cli --bin codegg` — clean, and the resulting binary is what the frames were captured with.

The same tier was re-run with this record and its frames in the tree and stayed green (148 passed,
0 failed in 89.6 s), so the record does not rest on a tree the guards have not seen.

### 4.1 What was not run

`scripts/verify.sh full` was not run, by the plan's own instruction (§11). No test was skipped to make a
claim here: the units that would have covered `share`/`unshare`/`export`, the seam queue and the
deferred-action drain are inside the 827 command tests.

### 4.2 The receipt environment, and the one failure it produced

The first attempt at a live turn failed with `general error: managed scratch path is not a real
directory`. That is an environment trap, not a product defect: the isolated `HOME` was
`/tmp/codegg-s001-receipt/home`, and on macOS `/tmp` is a symlink to `private/tmp`. The managed-scratch
allocator refuses any path with a symlinked component — the scratch tree must not be redirectable — so
**every** turn fails before a provider is called. Passing `HOME` as `/private/tmp/codegg-s001-receipt/home`
fixed it and the same repository then ran the turn in `s001-prompt-turn.svg`.

The second environment fact: the binary on disk predated the last source commit when the receipt was
first attempted, so it was rebuilt at the baseline before the frames in this record were taken. The
earlier frames were discarded rather than explained away.

## 5. Invariant review

1. **The daemon's `NeedsSession` answers stay.** No request shape changed in this milestone's non-LSP
   work, and the daemon's per-form refusals are untouched; the frontend now always supplies an
   identity because `with_session` creates one first. Held.
2. **A session created on demand is daemon-minted.** Held: the seam sends `CoreRequest::SessionCreate`
   and applies one route-validated completion; both receipt ids are rows the daemon wrote.
3. **Session listing stays meaningful.** **Not held.** See F1. The first half of the invariant does
   hold in the receipt — a view that has taken no action has no row at all, which is why
   `s001-start-sessionless.svg` shows a splash and an empty panel — but a session the seam bound
   and that holds nothing is listed.
4. **No action becomes a silent no-op.** Held, with one recorded carve-out: idle `/stop` stays silent
   on purpose, because the effect it would otherwise emit is the recorded one. The seam never fails
   silently — a full deferred queue, a missing command channel and a failed create each produce a
   message, and the tests that prove it are named in §4.
5. **Turning-off behaviour: an existing bound session behaves exactly as today.** Held: the five
   bound frames (`queue`, `control`, `share`, `stop`, Goal) are the pre-change behaviour.

## 6. Failure and recovery review

### 6.1 The seam's own failure paths

- A missing core client, a missing command channel, an absent project tab and an unresolvable project
  context each return a `SessionCreateRefusal` whose message names that cause. The test
  `missing_core_client_refusal_names_the_cause` pins the shape.
- A create that fails after actions were queued reports the failure and clears the queue
  (`daemon_failure_is_reported_and_clears_the_queue`), so the queue cannot outlive the session it
  was waiting for.
- The bound is enforced rather than discovered: `full_queue_reports_its_bound_without_exceeding_it`
  and `two_immediate_actions_share_one_session_create` are the two properties that make the queue
  safe — a bound, and one create for a burst.
- `runs_immediately_when_a_nonempty_session_is_bound` and
  `enqueues_then_drains_actions_after_successful_create` are the two halves of the ordinary path.

### 6.2 The idle `/stop` carve-out

`/stop` with nothing running is a silent no-op and the receipt shows it: `s001-stop-sessionless.svg`
is the same screen as the frame before it, no session is created, and no message appears. That is the
recorded effect, and it is the one place where "no action becomes a silent no-op" reads as "the action
had nothing to do". A stopped turn cannot be invisible in the same way, because the transcript stops
growing.

### 6.3 The receipt's own failures

Both are recorded in §4.2 rather than worked around: the symlinked-`HOME` scratch refusal, and a
binary older than the last source commit. Neither is a product finding.

## 7. Migration and compatibility review

No storage migration, no protocol change and no session-storage change in this milestone's converted
sites; the daemon's request shapes for `share`, `control`, `queue` and `stop` are what they were. The
one protocol change in this plan — the project locator on the read and completion DTOs — is ADR-0088's
and is recorded by S004's closure, not by a note here that would duplicate it.

Existing sessions are not touched. The receipt's bound half runs on a session the prompt created, so
it also shows the old behaviour is intact for a session that exists. Nothing was backfilled and no row
was rewritten.

## 8. Security review

- **Agent trust stays the gate.** The seam is where ADR-0086's per-directory grant is enforced (S002
  WP-E), so a denied directory cannot obtain a session through a converted action. Nothing in this
  milestone moved that check; converting a site moves it *behind* the same gate.
- **The receipt leaked nothing.** The isolated home held a stub credential value that is a literal
  placeholder string, no command printed it, and no frame contains it — the frames show a
  `codegg://share/` token and model names only. The share token in `s001-share.svg` belongs to a
  throwaway session in a throwaway home.
- **The owner's catalog was never opened.** Both runs used `HOME=/private/tmp/codegg-s001-receipt/home`
  and `CODEGG_DAEMON_HOME=/private/tmp/codegg-s001-receipt/daemon`; the real catalog and
  `~/.codegg/sessions.db` were not touched.
- **The finding is not a security finding.** Listing an empty session exposes nothing that the current
  window did not already hold.

## 9. Documentation and operations

This record and its frames are the S001 receipt. The plan's §17 disposition table stands as measured on
2026-12-10; §3.3 above is that table with the disposition and the receipt column added, and it does not
re-date the measurement.

For the next receipt in this subsystem, two operational facts are now written down instead of
rediscovered: the isolated `HOME` must be given its physical path on macOS, and the binary must be
rebuilt after the last source commit before frames are taken.

## 10. Unresolved findings

**F1 — medium — the listing rule is not implemented (ADR-0085 §4 rule 4).**
A session created by the seam and holding nothing is listed: `receipts/s001-sessions-list.svg` shows
`▸Untitled 0msgs` for `63265a27`, the session the same run's `/queue` bound, while the queue box said
`no prompts queued` and the `session` table held zero messages. Neither the store's list queries in
`crates/codegg-core/src/session/store.rs` nor `crates/codegg-tui/src/commands/sessions.rs` filters on
content, so the rule has no implementation to correct. The consequence the ADR named is real: an action
the user took for its own sake leaves a durable, listed, empty conversation behind, and a later launch
attaches to it as the most recent session — observed in this work when a second launch opened on an
empty session and showed "No messages yet" before doing anything.

**F2 — low — the Goal panel's host never leaves its placeholder.**
`receipts/s001-goal-panel.svg` shows the panel body saying `No active goal` while the hosted surface
beside it reads `Loading Goal… / It opens here when it arrives.` The panel knows the goal is absent;
the host does not. Cosmetic, not session-related, and not introduced by the seam — the placeholder is
`PlaceholderState::Loading` in `crates/codegg-tui/src/panels/hosted.rs`.

**F3 — informational — the receipt's ladders are the fallback set.**
The stub publishes no capability catalog, so every model row renders `default · off · fallback`. The
frame proves the ladder is rendered and is not gated on a session, not that a populated ladder arrives
over the wire; that property is `ladder_spans`' unit tests, not this receipt.

**F4 — informational — the receipt does not exercise the seam's refusal copy, nor the sessionless
Control and Goal panels.**
The four `SessionCreateRefusal` messages are proved by unit tests, not by a frame: producing a missing
command channel or an absent project tab on screen would require breaking the very wiring the receipt
depends on. The same is true of the sessionless deferral for `/control` and the Goal panel — the seam
binds a session for `OpenControlPanel` and `OpenGoalPanel` and its tests assert that, but a frame of
it would only show a session being created and the panel opening, which `/queue`'s sessionless frame
already shows for the same seam and the same code path.

## 11. Roadmap disposition

**Corrective implementation plan required.**

The corrective is bounded and does not reopen the conversion: implement ADR-0085 §4 rule 4 so a
session with no content is reachable for its own window and absent from the list, with a regression
test that asserts the absence for a seam-bound empty session and the presence for one that holds a
turn, a queue entry, a goal or a share. The ADR's §7 constraint applies to the fix — it must not be
implemented by deleting or hiding rows that hold content.

S002's dependency is unaffected: it needed the seam to exist, and the seam exists and is tested. S003
is independent. What S002 and S003 must not do is copy the seam's creation path without the listing
rule, which would multiply F1 across surfaces.

## 12. Registry updates

- `plans/registry.md` milestone row for the subsystem: S001's status becomes corrective pass required
  with this record and receipt id named, and the "live receipt outstanding" clause is retired.
- `plans/registry.md` milestone-detail row for S001: same, plus F1 named as the outstanding corrective.
- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` §12 row for S001: same status, and
  the listing rule named as the unmet invariant.
- `plans/implementation/sessionless-ide-surface-corrective/001-no-action-waits-for-a-session.md`
  `Status:` line: `ready for handoff` becomes the corrective-pass status this record states.

## Source verification

Checked 2026-12-11 against `38f719150`: `session_seam.rs` (`with_session`, `DeferredAction`,
`MAX_DEFERRED_ACTIONS`, `SessionCreateRefusal`), `components/dialogs/model.rs`
(`CapabilityCatalogState`, `ladder_spans`), `commands/sessions.rs` and
`crates/codegg-core/src/session/store.rs` (the list queries carry no content filter),
`panels/hosted.rs` (the Goal placeholder), the six seam tests by name, and the 13 frames under
`receipts/s001-*.svg` read back for their embedded text. The guard's output, the 827 command tests,
the 6 seam tests and the 148 plain guards were re-run at that commit for this record.
