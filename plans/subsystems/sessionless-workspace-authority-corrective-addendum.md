# Sessionless Workspace Authority Corrective Addendum

Status: closed — all six milestones (C001–C006) are closed.

Long-term references:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`
- `plans/002-long-term-roadmap.md`

Related ADRs:

- `plans/adrs/ADR-0080-daemon-effect-command-scope-authority.md` — **accepted 2026-12-04, on the decision owner's instruction to accept it as written. C001 is unblocked; C002 and C003 may not be accepted before it lands.**
- `plans/adrs/ADR-0033-directory-tied-project-identity-and-client-working-directory.md` — a directory is a locator; identity is registered.
- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` — the daemon executes and re-authorizes; this line does not change that.

Supersedes, in the narrow parts named here:

- The classification of the startup `run_store_unavailable` dialog under "Three things that look like defects and are not" in `plans/closure/tui-workspace-central-surface-corrective/live-receipt-006-010.md`. It is withdrawn for the first-launch case: the error was reproduced on 2026-12-04 against the installed 0.1.0 binary in a directory the daemon had never seen, with a fresh daemon home and no manifest, before any input.
- `plans/subsystems/tui-panel-reachability-corrective-addendum.md` owns "panels must work before a session starts" for the panels it reached. This line owns the daemon-effect half it did not reach.

## 1. Purpose and ownership boundary

This line owns **which workspace a daemon-effect command may name**, and every readout that cannot exist until that question is answered:

1. the command scope a frontend sends for a daemon-effect command;
2. what the daemon concludes when the scope names no session;
3. the refusal vocabulary that distinguishes "nothing is bound" from "the binding failed";
4. the panel readouts that depend on a resolved workspace — the file tree, the Git block, the token and context readouts, and the changed-file rows.

It does **not** own the project catalog, workspace registration semantics, the run store's format, the scheduler, the writer fence, session lifecycle, the interactive terminal's PTY ownership, or the wording of absence on surfaces that do have a resolved workspace. Those belong to the sibling lines named in §3.

The owner's finding this line answers, verbatim: "Core issue: Codegg MUST be able to opperate without needing to start a chat with a model just to use them. Codegg must be able to operate IDE functionality without reliance on LLM."

## 2. Work classification

### Invariants

- A daemon-effect command that opens a run names a workspace the daemon itself assigned. No frontend invents an identity, and no path travels in an identity field.
- A refusal keeps its reason. A resolver error is never collapsed into an empty value that the caller must interpret.
- Naming a workspace is not authorization. The daemon still re-authorizes the inner request (ADR-0052).
- No session is created to make a scope exist. A session is a conversational artifact, not a permission.

### Capabilities

- The runtime policy read, the team list, the task list, the sessions list and the Files panel work at first launch in a directory the daemon has never seen.
- The Git block states the truth about the workspace it is bound to, and never reports a definite absence it did not establish.
- The file tree follows what the agent is doing, without a manual keypress.
- Token and context readouts move as a turn progresses.
- A changed-file row can show its `+N/-M` where the surface has the counts.
- A resumed session shows its transcript.
- A run continues while the TUI is closed and is resumable on reopen, with that proved rather than assumed.

### Infrastructure

- One scope reader for every daemon-effect command (replacing the per-caller derivation that made the split invisible).
- Resolver errors propagated to the refusal as a typed reason.

### Polish

- Refusal text: "no workspace is bound" and "the workspace could not be resolved: <reason>" are different sentences and must look different.

## 3. Non-goals

- A new `CoreRequest` family, a new protocol field, or a change to `CommandCatalogScopeDto`'s shape. The fields already exist; this line changes what fills them.
- Registering a directory on a catalog miss. `ProjectContextResolver::resolve_directory` stays lookup-only; the frontend's bootstrap stays the registration act (ADR-0033).
- Moving the interactive terminal off the session. C003 asks whether that is possible; it does not presume the answer.
- The absence vocabulary of surfaces that *are* resolved — "nothing to show yet", "press i for a shell", the toast frame. That is `plans/subsystems/tui-absence-and-box-behaviour-corrective-addendum.md`.
- Findings from `agentfindings.md` that this line does **not** own, named so they are not silently dropped: **`/worktree` does not resolve worktrees** — already owned by `plans/subsystems/command-surface-projects-and-worktree-corrective-addendum.md` M004–M006, which replaces the deep link with a worktree manager and is **blocked on ADR-0077 acceptance**; **LSP must be proven working** — owned by the active `plans/subsystems/daemon-lsp-corrective-addendum.md` line, which needs an end-to-end receipt rather than a new owner, and is left to that line's closure evidence; **`/sessions` rename and the `r` key** — `crates/codegg-tui/src/commands/sessions.rs::dispatch_rename` does not rename: it raises an info dialog reading "Use /sessions to rename - select and press Enter", so the command is an instruction to a surface. Whether that surface's `r` key renames was not verified. This is **unassessed** and unplanned here.
- Reopening the closed project-catalog, worktree-orchestration, or checkout-mediation lines.

## 4. Current state

Evidence from this tree and from a live run on 2026-12-04.

**The split.** `crate::command_route::scope_for` derives the scope from `app.session_state.session` — the attached session. Its doc comment states the consequence as intended: "A command the user runs with no session attached has no project or workspace to name, and the scope says so with empty identities." `App::bootstrap_launch_project_context` meanwhile registers the launch directory and stores the daemon-assigned identities on the **active project tab** through `ProjectTabs::set_active_identities`. Two stores, one reader, and the reader does not read the writer's.

**The consequence in the daemon.** `crate::core::daemon_commands::command_workspace_root` parses `scope.project_id` and `scope.workspace_id`; on any failure it returns an **empty** `PathBuf` and discards the reason. With no injected run store, an empty root yields `REFUSAL_RUN_STORE_UNAVAILABLE`: "the command's workspace could not be resolved, so its run cannot be recorded".

**What the owner sees.** At first launch in an unseen directory, before any input: `Runtime policy: Policy preference read failed (run_store_unavailable): the command's workspace could not be resolved, so its run cannot be recorded`. The same refusal reaches the team list and the task list. The sessions list fails separately, with `project_context_required` carrying `invalid_project_context: project/workspace context is not executable` from `src/server/scope.rs::require_explicit_project` — a different route and a different code, and two findings rather than one.

**What works without a session.** `App::project_execution_context` resolves from the active project tab rather than the session, gating only on an in-flight activation. The panel gates are heterogeneous: `crates/codegg-tui/src/commands/panels.rs` refuses `Goal` and `Control` with `no active session` and `Collaborators` with `no active project`, each on a different condition. `command.execute` requires the session. Three different preconditions across three surfaces is why the defect reads as arbitrary rather than systematic, and C002 must produce the full per-panel table before unifying any of them.

**The Files refusal.** `App::project_execution_context` returns "session workspace is being resolved; wait before starting new work" while `dialog_state.session_activation_request.is_loading()`. In the owner's frame that message is on screen together with an empty tree and no activation in flight, so either the request never completed or the flag was never cleared. C002 must establish which; this document does not decide it.

**The Git block.** `populate_session_panel` substitutes default Git data when no session is bound, and the renderer's absence state prints `not a git repo`. A directory that is a git repository therefore reports a definite absence that was never probed. Reproduced 2026-12-04: the Git block read `not a git repo` for a repository with a commit. The probe itself already chooses a real filesystem root; the substitution happens downstream of it.

**The file tree.** The tree has an explicit rebuild path with several command callers, but the list is cached across hide and show and refreshes only on open-empty, workspace change, scope navigation, or the user's `r`. `AppEvent::FileChanged` is received, updates `session_state.changed_files`, calls `sidebar.set_file_changes` and spawns the diff-stat task — and does not call `file_tree::rebuild`. A fine-grained trigger already exists and is simply not wired.

**The changed-file rows.** `crates/codegg-tui/src/app/state/session.rs::ChangedFile` carries `path`, `action`, `diff_preview` and `diff_state` — no counts. Counts do exist and are rendered elsewhere: `dialogs/review.rs` renders ` +{}/-{}`, and the git payload, `ChangedFileSummary` and `ReviewItem` all hold `insertions`/`deletions`. Two evidence passes disagreed about whether the sidebar already renders a stat; C004 resolves that before changing anything, and the discrepancy is recorded rather than smoothed over.

**The resume path.** `start_activate_session` issues `SessionLoad`; `set_session_with_workspace_root` queues `LoadSessionMessages`, which issues `SessionMessagesLoad`; `apply_session_messages_loaded` pushes into `messages_state.messages.messages` behind a guard on the active session id. The apply point exists. Whether the load completed, was dropped by the guard, or returned no rows requires the daemon's `SessionMessagesLoad` arm, which is C005's first read.

**Run survival — a question, not an answer.** The interactive-process path is explicit and verified: `src/core/interactive_process_attach.rs` documents that "Detach and disconnect only drop attachments", so a PTY survives a client going away. That is **not** the agent-turn path, and this document did not read whatever runs when a transport closes with a turn in flight. The owner's requirement — "closing the tui should not cause any active LLM sessions to abort" — is therefore a **requirement whose current behaviour C006 must establish**, not a behaviour this planning pass may assert. If the reading finds a cancellation path, that is the defect; if it finds none, the milestone becomes the proof it was always going to need.

## 5. Target architecture

- **One scope reader.** `scope_for` returns the active tab's daemon-assigned `project_id` and `workspace_id`, plus `session_id` when a session is attached. A session-scoped form narrows to the session's own binding under ADR-0080 §2.
- **The daemon distinguishes three states**, not one: bound and resolved; bound but unresolvable (with the resolver's reason); unbound. Only the last is `run_store_unavailable`; a form that needs a session refuses with `REFUSAL_NO_SESSION`.
- **Panels read the same binding** the command scope names, so a surface and the command behind it cannot disagree about which workspace they are in.
- **Absence is a state, not a default.** The Git block has `Loading`, `Probed(no repository)`, `Probed(repository)` and `Failed(reason)`; the renderer picks a sentence per state and never prints a probed absence it did not observe.

## 6. Dependency graph

```text
C001 scope authority  (ADR-0080, hard gate)
    |
    +--> C002 sessionless surfaces and truthful Git state  (hard)
    |        |
    |        `--> C003 sessionless terminal  (hard + decision D2)
    |
    +--> C004 live panel data  (interface: needs the binding, not the rest of C002)
    |
    `--> C005 resume transcript  (soft: diagnosable independently)

C006 background-run proof  (operational; independent of all of the above)
```

C001 is a hard gate for C002 and C003 and an interface dependency for C004 and C005: they can be diagnosed before it lands, but not accepted, because a fix that resolves the workspace differently would invalidate their evidence.

## 7. Milestones

### C001 — The command scope names the bound workspace

Class: invariant

Objective: implement ADR-0080. `scope_for` reads the active tab's daemon-assigned identities; the daemon's scope resolution distinguishes unbound from unresolvable and carries the resolver's reason into the refusal.

Dependencies: ADR-0080 accepted.

Deliverable boundary: `crates/codegg-tui/src/command_route.rs`, `src/core/daemon_commands.rs`, and the tests that pin the refusal. No new protocol field, no storage change.

User or operator value: the first-launch policy read, team list and task list stop refusing in a directory the daemon has never seen. The sessions list is **not** this milestone's: it fails on a different route (see C002).

Exit conditions: a unit test that the scope reads the tab when no session is attached; an integration test that the policy read succeeds with no session in a freshly registered directory; a negative test that an unbound tab still refuses with `run_store_unavailable` **and** a reason; a negative test that a session-scoped form with no session refuses with `no_session`; the existing `REFUSAL_RUN_STORE_UNAVAILABLE` pins green or rewritten with old and new expectations quoted.

Deferred work: sessionless terminal (C003); any change to registration.

### C002 — Sessionless surfaces are usable, and Git tells the truth

Class: capability

Objective: with C001 landed, make the first-launch experience usable and truthful: the Files panel lists a freshly opened directory, the Git block never reports an absence it did not probe, and the sessions list stops failing on its own route.

Dependencies: C001 (hard).

Deliverable boundary: `app/project_session.rs` (the loading latch), `app/render.rs::populate_session_panel`, `components/sidebar.rs` (the Git states), `commands/git_sidebar.rs` if the probe needs a root it does not get, and `src/server/scope.rs::require_explicit_project` for the sessions-list route — the second finding ADR-0080 names, which no other milestone owns.

User or operator value: opening CodeGG in a directory shows that directory's files and its real Git state, with no model in the loop.

Exit conditions: a live receipt at 150x45 and 240x45 showing files listed, a truthful Git block and a loaded sessions list in an unseen directory; the loading-latch cause named in the closure record; a test that an unprobed panel renders a "not yet known" state rather than "not a git repo"; the existing `sidebar_distinguishes_loading_failure_and_absence` test extended to drive the probe, not just set fields; the sessions-list route verified separately from the command route, so fixing one cannot be reported as fixing both.

Deferred work: the interactive terminal (C003).

### C003 — The interactive terminal without a chat session

Class: capability

Objective: implement terminal creation from a bound workspace with no session. The PTY is owned by the **workspace**, not by the chat session, so a terminal works in the launch directory without inventing a conversation.

Dependencies: C001 (hard); **decision D2 — answered 2026-12-04, option (b)**.

Deliverable boundary: the decision record first; then the terminal resolver and its ownership. The resolver keys the PTY on the bound workspace's daemon-assigned identity rather than on a session, through the daemon. A session-owned terminal keeps its existing behaviour, and no session is created to obtain a PTY.

User or operator value: a shell in the launch directory without inventing a conversation.

Exit conditions: a live receipt of a working shell with no session in a freshly registered directory; the decision record naming the workspace-keyed request and the daemon's serialization of attachments; a negative test that an unbound workspace refuses without spawning; a negative test that a detached PTY is not reported as attached.

Deferred work: terminal multiplexing, persistence across restart.

### C004 — Live panel data

Class: capability

Objective: the file tree follows the agent, and the readouts that can move do move.

Dependencies: C001 (interface).

Deliverable boundary: wire `AppEvent::FileChanged` to `file_tree::rebuild` (or a debounced equivalent) and to the changed-file rows; establish whether `AgentFinished` justifies one coarse rebuild; determine whether token/context readouts are turn-completion data by design and, if so, say so in the docs rather than implying continuous counters; plumb the `+N/-M` counts into `ChangedFile` and render them on the session's changed-file rows, keeping the review dialog's existing diffstat (D3 answered 2026-12-04: **both**).

User or operator value: a user watching a run sees the files it touched and the truth about what it spent.

Exit conditions: a test that a `FileChanged` event causes a rebuild; a live receipt showing a tree updated by a tool call without a keypress; the `+N/-M` counts rendered on the session's changed-file rows **as well as** in the review dialog, with both proven by a test.

Deferred work: a filesystem watcher for out-of-band changes.

### C005 — A resumed session shows its transcript

Class: capability

Objective: reopening CodeGG and opening the last session restores its messages.

Dependencies: C002 (soft).

Deliverable boundary: read the daemon's `SessionMessagesLoad` arm, then decide among the three candidates the evidence leaves open (load not completed, guard dropped it, daemon returned zero rows) and fix the one that holds.

User or operator value: continuity of work; no re-reading a wall of text.

Exit conditions: a live receipt: submit a turn, close the TUI, reopen, open the session, see the turn. The receipt stores the frames.

Deferred work: cross-restart scroll position and selection (see the sibling presentation line).

### C006 — Proof that a run survives the TUI

Class: capability

Objective: prove, with stored evidence, that closing the TUI does not abort an accepted turn and that reopening shows it still working.

Dependencies: none (operational).

Deliverable boundary: a scripted two-process cycle against an isolated lane: start a turn that takes longer than the detach, close the TUI, reopen, observe the run's progress and its completion.

User or operator value: confidence that a long run is not hostage to a terminal window.

Exit conditions: a stored receipt (frames plus the daemon's run record) showing the same run across the detach; the code path that performs detachment named in the closure record.

Deferred work: reattaching live progress to a reopened frontend if the receipt shows it is absent.

## 8. Cross-cutting requirements

### Storage and migration

None. No schema change, no stored reinterpretation. The tab's identities are already persisted in the manifest.

### Protocol and compatibility

The wire shape is unchanged. An older frontend keeps working against a newer daemon and vice versa; only the refusal an unbound caller receives changes.

### Security and authorization

The daemon keeps refusing what it cannot audit, keeps re-authorizing the inner request, and keeps the remote-attach gate: the bootstrap registers the frontend's own launch directory, never a client-supplied path.

### Concurrency, cancellation, and recovery

A command issued while the bootstrap is still in flight must fail observably — a typed `workspace_unresolved` reason — rather than indistinguishably from a permanent failure. Detach must remain non-cancelling; if any path can cancel on disconnect, it is a defect this line records.

### Observability and audit

The refusal carries the resolver's reason. A run still records its workspace; the difference is that it now has one.

### Performance and resource use

A tree rebuild per `FileChanged` can be expensive on a large repository; C004 measures and debounces if needed rather than assuming.

### Documentation and operations

`architecture/tui.md` and `docs/tui.md` gain the sessionless contract; `architecture/workspace.md` gains the scope rule; the `run_store_unavailable` classification in the two closure receipts is annotated, not rewritten (closure records are historical evidence).

## 9. Verification strategy

- Unit: scope derivation, the three daemon states, the refusal reason.
- Integration: a freshly registered directory, no session, the policy read and the Files list.
- Live: `tui-test` lanes with a fresh daemon home for every milestone, at 150x45 and 240x45, with the SVG stored under `plans/closure/sessionless-workspace-authority-corrective/receipts/`.
- Negative: unbound tab; session-scoped form with no session; a Git probe that genuinely finds no repository.
- Non-regression: the existing `REFUSAL_RUN_STORE_UNAVAILABLE` pins and `tui_usability_fixes.inc` Git tests.

## 10. Risks and decision points

- **D1 — ADR-0080 — answered 2026-12-04.** The owner accepted the scope change as written. C001 is unblocked. C002 and C003 still may not be accepted before it lands, because their evidence would be measured against a different scope.
- **D2 — Who owns the PTY without a session — answered 2026-12-04, option (b).** The owner chose the **workspace-owned** PTY: a terminal opens in the bound workspace with no chat session. The daemon remains the execution owner (ADR-0052); the PTY is keyed on the workspace's daemon-assigned identity; no session is created to obtain one; and an existing session-owned terminal keeps its behaviour. C003 is therefore unblocked and implements the workspace-keyed branch rather than a refusal.
- **D3 — Where a `+N/-M` belongs — answered 2026-12-04, option "both".** The owner chose **both**: the review dialog keeps the diffstat it already renders, and the session's changed-file rows also carry the counts. The counts are therefore plumbed into `ChangedFile` and rendered on those rows. C004 is unblocked and makes the change.
- **Risk — the second refusal.** Fixing the command scope will not fix `require_explicit_project`. C002 owns that route and its exit conditions require it to be verified separately, or the owner will report the same failure again.

## 11. Completion definition

Closed when: a fresh directory launch shows no `run_store_unavailable` anywhere; files and Git state are truthful with no session; a resumed session shows its transcript; a `FileChanged` event refreshes the tree; and a run is proven to survive a TUI close. Each with stored evidence.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| C001 scope authority | closed | `plans/implementation/sessionless-workspace-authority-corrective/001-the-command-scope-names-the-bound-workspace.md` | `plans/closure/sessionless-workspace-authority-corrective/001-status.md` | none |
| C002 sessionless surfaces and Git truth | closed | `plans/implementation/sessionless-workspace-authority-corrective/002-sessionless-surfaces-and-truthful-git.md` | `plans/closure/sessionless-workspace-authority-corrective/002-status.md` | none |
| C003 sessionless terminal | closed | `plans/implementation/sessionless-workspace-authority-corrective/003-the-terminal-without-a-chat-session.md` | `plans/closure/sessionless-workspace-authority-corrective/003-status.md` | none |
| C004 live panel data | closed | `plans/implementation/sessionless-workspace-authority-corrective/004-live-panel-data.md` | `plans/closure/sessionless-workspace-authority-corrective/004-status.md` | none |
| C005 resume transcript | closed | `plans/implementation/sessionless-workspace-authority-corrective/005-a-resumed-session-shows-its-transcript.md` | `plans/closure/sessionless-workspace-authority-corrective/005-status.md` | none |
| C006 background-run proof | closed | `plans/implementation/sessionless-workspace-authority-corrective/006-proof-that-a-run-survives-the-tui.md` | `plans/closure/sessionless-workspace-authority-corrective/006-status.md` | none |

## Source verification

2026-12-04 (owner decisions D2 and D3 recorded) — the owner's answers were taken verbatim from the questionnaire response: D2 = option (b), "PTY becomes workspace-owned — a terminal opens in the bound workspace with no chat session"; D3 = "both". The D2 consequence recorded above is architectural and is carried by milestone C003's decision record; nothing about the resolver, the daemon request surface or the `ChangedFile` type was re-read in this pass, so C003's and C004's work packages remain the first reading of those symbols.

2026-12-04 — read against `feat-auto-20261128-eff72923` at `7ea5d47b7`, plus a live run of the installed 0.1.0 binary in an isolated lane. The symbols named here (`scope_for`, `command_workspace_root`, `bootstrap_launch_project_context`, `set_active_identities`, `populate_session_panel`, `require_explicit_project`, `file_tree::rebuild`, `apply_session_messages_loaded`) were read directly. The changed-file stat question is recorded as a discrepancy between two evidence passes and is deliberately not resolved here.

2026-12-04 (milestone plans written, same branch at `1c40b84cb`) — re-read for C001–C006: `command_route.rs::scope_for` and its doc comment, `core/daemon_commands.rs::command_workspace_root` and both `REFUSAL_RUN_STORE_UNAVAILABLE` sites, `app/mod.rs::bootstrap_launch_project_context`, `ProjectTabs::set_active_identities`, `app/project_session.rs::project_execution_context`, `app/render.rs::populate_session_panel`, `components/sidebar.rs`'s "not a git repo" branch, `runtime/app_events.rs`'s `FileChanged` arm, `commands/file_tree.rs::rebuild`, both transcript load paths and `apply_session_messages_loaded`. **Not re-read this pass:** `src/server/scope.rs::require_explicit_project`, which C002 work package A reads before changing it; the Git probe's root source; and whether closing the TUI sends anything the daemon treats as a cancel (C006 work package A).

2026-12-05 (status reconciliation) — re-read the six milestone closure records' first Status: lines and the record links in the §12 table for this edit; no production source was re-read.
