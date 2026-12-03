# TUI Surface Correctness and Usability Milestone M003 — Silent failure, async discipline and path containment

Status: ready for handoff
Repository baseline: `06c339673`

Source roadmap: `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` §7 (M003)

Long-term requirements:

- `plans/000-long-term-specification.md` §4.4 — the frontend's action is not a command; a frontend effect that crosses the boundary is dispatched by identity and accounted for.
- `plans/000-long-term-specification.md` §4.7 — explicit conflict diagnostics over silent ones.
- `plans/000-long-term-specification.md` §13 — the TUI is a projection of daemon state.
- `plans/000-long-term-specification.md` §26 — a failed operation leaves evidence rather than nothing.
- `plans/000-long-term-specification.md` §27 — project authorization is enforced server-side, and a frontend-local read stays inside the workspace it was given.

Applicable ADRs: none. No protocol variant, storage change, catalog change or authorization rule is introduced; every item restores a rule the frontend already claims to hold.

Primary class: capability + invariant

## 1. Objective

No gesture disappears without a reason, no completion lands outside the request it belongs to, and no frontend-local read escapes the workspace. The audit recorded these cases: goal mutations that report only to a log, three command paths that return without a word, an optimistic transcript echo that survives a refusal, two spawns outside the task registry, a review open with no staleness check, a research service built from the ambient root, a diff reader with no containment, a picker that decides locality from the mode enum, a notification failure that is log-only, and a log tail read synchronously on the open path.

## 2. Why this milestone is ready

No hard dependency. The async helpers the fix uses — the registered spawn, the request-scoped state and the completion dispatch — are already in the crate and already used by the neighbouring command paths.

Interface dependencies are stable: the core request and response types are unchanged; the completion dispatch in `runtime/command_dispatch.rs` is the existing single entry point; the project execution context is the existing scope authority.

## 3. Current implementation evidence

Read at baseline `06c339673`.

- **Goal mutations report only to a log.** `commands::goals::handle_goal_set`, `commands::goals::handle_goal_from_file` and `commands::goals::handle_goal_simple` each take the core client, spawn a raw task and report the outcome with `tracing::info!` or `tracing::warn!`. No completion command is posted, so nothing reaches the user and nothing waits on a request. The sibling starters, `start_goal_show` and `start_goal_checkpoint`, do post a completion and are the pattern to copy. The core client being absent is also a silent return.
- **Three command paths return without a word.** `commands::tasks::start_list_tasks` returns when the session has no workspace id; `commands::tasks::start_task_schedule` returns when there is no session and when the session has no workspace id; `commands::tasks::handle_spawn_subagent` returns on an empty prompt, on a missing core client, on a missing session and on a failed project execution context. The same file's completion paths always post an error-bearing completion, so the early returns are the exception rather than the rule.
- **An optimistic transcript echo survives a refusal.** `handle_spawn_subagent` appends the `@agent` prompt to the transcript before the daemon confirms. The completion handler toasts the failure but never retracts or annotates the echoed row, so a refused delegation reads as accepted in the history.
- **One request state is shared by two operations.** `start_task_schedule` begins the task *delete* request state to carry a *schedule* operation, so a delete and a schedule invalidate each other's completion.
- **Two spawns are outside the task registry.** `app::input`'s run-detail path spawns a raw task with no request id and discards the send result with a discarded error, and the completion arm in `runtime/command_dispatch.rs` pushes the dialog unconditionally, so a late load lands over whatever the user has moved to. The neighbouring job-detail path carries a request id and drops a stale completion. The plugin command starter uses the unregistered spawn helper, which is the only such site in the command directory.
- **A review open has no staleness check.** `commands::change_review::open_via_daemon` posts the daemon's answer with no request id, and `apply_opened` applies it unconditionally, so a slow first open can replace a faster second one. The same file's accept path carries the guard the open path omits.
- **The research commands build a service from the ambient root.** `commands::research::start_research_list_runs` and its two siblings take the active workspace root, default it to an empty path when there is none, and construct a local research service in the frontend, which then reads the filesystem itself. The neighbouring command paths resolve their project through the execution context and ask the daemon.
- **The diff reader contains nothing.** `file_diff::compute_diff_stats` uses an absolute path as it stands, or joins a relative one onto the project directory, and then stats, probes and reads it with no canonicalization and no check that the result stays inside the workspace. The path comes from an event, not from a user-typed argument, and the text-authority guard's file list does not cover this module.
- **The picker decides locality from the mode enum.** `App::open_project_picker` and the workspace-dashboard copy of it compute locality as `matches!(mode, AppMode::Embedded)`, so the socket frontend — which is not the embedded mode — is refused with "Raw path registration requires a local TUI context". The transport authority rule in this codebase is the opposite: transport identity is asked of the app, not inferred from the mode enum, and the prompt and permission paths already do it that way.
- **A notification failure is log-only.** `commands::tasks::apply_notification_sent` takes the app handle — and does not use it — and writes the error to the log; a failed notification is indistinguishable from a successful one in the UI. The unused handle is the shape of a message that was meant to be shown.
- **The log tail is read synchronously on the open path.** `App::open_logs_window` calls a helper that opens the daemon log file, seeks and reads up to the tail bound inline, on the UI thread, every time the surface is opened.

Checked and deliberately excluded: `commands::session_selection::start_model_select_persist` returns early when no daemon is attached, and both that function and its caller document that the choice is recorded on the tab and applied when a session binds. That is a documented design, not a silent drop, and this milestone does not change it.

Not covered: the audit did not read every command module in the directory, and the daemon-side handlers behind these requests were out of scope.

## 4. Invariants that must not regress

- **One completion path.** A completion is applied by the existing dispatch entry point; no new router is introduced.
- **A registered task is cancellable and reapable.** Every task this milestone touches joins the task registry with a kind, so a tab switch or a cancel can stop it.
- **A stale completion is dropped, never applied.** The route and generation checks the surrounding code already performs stay in place.
- **The daemon owns the effect.** The research change moves a frontend-local read to the daemon rather than keeping a second authority.
- **Workspace containment is absolute.** The diff reader refuses a path that leaves the workspace root, including a symlink that resolves outside it.
- **No new user-facing command, key or toast type** is introduced; every message uses an existing channel.

## 5. Scope

### In scope

- The goal starters, the task starters and the subagent starter: every early return reports the reason, and the optimistic echo is retracted or annotated.
- The schedule and delete request states: separate them.
- The run-detail path and the plugin command path: register them, scope them, and make their completions request-scoped.
- The review open path: carry a request id and drop a stale completion.
- The research commands: resolve the project the way their neighbours do.
- The diff reader: contain the path.
- The project picker's locality decision: ask the app's transport identity.
- The notification failure: say so.
- The log tail: read it off the open path.

### Explicitly out of scope

- The model-selection early return, which is documented intent.
- The editor's, composer's and panel host's async paths.
- The daemon-side handlers these requests reach.
- The transcript's click and search arithmetic (M002).
- The dialog surfaces (M001), the geometry (M004) and the narrow-terminal surfaces (M005).

## 6. Required production changes

### 6.1 Every early return that answers a gesture names the reason

A refusal uses the channel the surrounding code already uses for a refusal — a toast, a usage box or an error-bearing completion — and it names the missing thing: no daemon, no session, no workspace, an empty prompt. A refusal that names itself is not a new feature; it is the difference between a dead key and an explained one.

### 6.2 The goal starters become ordinary command paths

Each goal starter uses the registered spawn helper and posts a completion carrying the result and any error. The completion handler surfaces the error the way the neighbouring goal completions already do. The core client being absent is a refusal with a message, not a silent return.

### 6.3 The optimistic echo is honest

The subagent echo either waits for the completion or is retracted when the daemon refuses. The transcript must not claim a delegation that did not happen.

### 6.4 Two operations, two request states

The schedule path begins its own request state; the delete path keeps its own. One operation's completion can no longer invalidate the other's.

### 6.5 The two unregistered spawns become registered, scoped completions

Both paths use the registered spawn helper with a task kind, carry a request id on their completion, and drop a completion whose request is no longer current. A send that fails is reported rather than discarded.

### 6.6 The review open carries its request

The open path begins a request state, threads the id through the completion and applies it only when the request is current. The accept path's guard is the model.

### 6.7 The research commands ask the daemon

The three research starters resolve the project through the execution context and issue the daemon request their response type already describes. The frontend's local research service construction goes away, and the three test-only duplicates that mirror it are deleted rather than annotated.

If the daemon does not yet expose the research effect, that is a daemon-side gap: this milestone then stops at that item and reports it, rather than keeping the ambient-root read.

### 6.8 The diff reader refuses what leaves the workspace

The reader canonicalizes the resolved path and refuses it when it is not inside the workspace root. An absolute path is re-rooted or refused; a relative path that climbs out is refused. The refusal is a skip with a reason, which is the shape the reader already uses for a directory, a large file and a binary.

### 6.9 The picker asks the app, not the mode enum

Both places that compute locality use the app's transport identity, the same way the prompt and permission paths do.

### 6.10 The notification failure is visible

A failed notification produces a warning toast, the way the neighbouring task completion does.

### 6.11 The log tail is read off the open path

The tail is read by a registered task with a loading state, and the surface shows what it has while the read is in flight. The read stays bounded by the existing tail bound.

### 6.12 The guard

Add a guard that fails when the TUI crate spawns a task outside its async helper module, and when the diff reader's path resolution does not go through the containment helper. The guard carries a `--self-test` and is wired into `scripts/verify.sh`'s `run_guards()`.

## 7. Ordered work packages

1. **W1 — the diff reader's containment.** The security-relevant item, and the smallest. Independent of everything else.
2. **W2 — the picker's locality.** Independent; two call sites.
3. **W3 — the goal starters.** Independent of the task paths.
4. **W4 — the task paths' early returns and the request-state split.** One file, one owner.
5. **W5 — the optimistic echo.** Follows W4, because it needs the completion to arrive.
6. **W6 — the two unregistered spawns.** Independent of each other.
7. **W7 — the review open's request.** Independent.
8. **W8 — the research commands.** The one that may stop on a daemon-side gap.
9. **W9 — the notification failure and the log tail.** Independent of each other.
10. **W10 — the guard and the receipts.**

## 8. Failure, cancellation, restart, contention semantics

Every task this milestone registers becomes cancellable and reapable through the existing registry, so a tab switch or an explicit cancel stops it. A completion that arrives after its request is stale is dropped, and the surface returns to its pre-request state.

The optimistic echo has one new case: the daemon refuses. The transcript must return to a state that does not claim the delegation, and the refusal must be visible. The task's own cancellation must not leave a half-echoed row either.

The log tail read moves off the open path, so the surface has a loading state for the first time. The loading state must not look like an empty log.

## 9. Compatibility and migration

No public type changes and no wire changes. The goal and research starters post completions that the crate's internal command type already carries, or that this milestone adds to it; the type is crate-internal and is not serialised.

The research change removes a frontend-local filesystem read. If any consumer depended on the frontend reading the filesystem directly, that consumer moves to the daemon's answer instead — the audit found no such consumer.

## 10. Required tests

- **Unit:** each early return produces the message that names its missing precondition; the goal starters post a completion on success and on failure; the schedule path begins its own request state and a delete completion does not clear it; the subagent echo is absent after a refusal; the run-detail and plugin completions are dropped when their request is stale; a review open whose request is no longer current is not applied; the diff reader refuses an absolute path outside the root, a relative path that climbs out and a symlink that resolves outside, and accepts a path inside.
- **Existing families:** `cargo test -p codegg-tui --lib` and the `tui_render` family pass unchanged.
- **Live receipt (`tui-test`, required):** the goals, tasks and queue surfaces in a session-less lane, showing that each refusal names itself instead of leaving the screen unchanged. At 80x24 and 150x45.
- **Anti-vacuity:** the guard's `--self-test` injects a raw spawn in the crate and an uncontained path resolution, and must fail on both.

## 11. Required verification commands

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
python3 scripts/check_tui_effect_registration.py --self-test
python3 scripts/audit_legibility.py --check
scripts/verify.sh quick
```

## 12. Documentation updates

- `docs/tui.md`: the refusal messages the user can now see, and the research surfaces' daemon-backed behaviour.
- `architecture/tui.md`: the async lifecycle section gains the rule that a frontend effect is a registered task with a request-scoped completion, and the transport-authority rule is restated for the picker, with the paired skill at `.opencode/skills/tui/SKILL.md` updated in the same change.
- `plans/registry.md`: the milestone moves to active when work begins.

## 13. Acceptance criteria

- Every command path that cannot run for want of a daemon, a session or a workspace says which one.
- A goal mutation's success or failure reaches the user.
- A refused delegation leaves no row in the transcript claiming it happened.
- A schedule and a delete no longer invalidate each other.
- The run-detail and plugin paths appear in the task registry and drop a stale completion.
- A slow review open does not replace a newer one.
- The research surfaces read through the daemon, not through the frontend's own filesystem access.
- The diff reader refuses a path outside the workspace root.
- The project picker works in the socket frontend.
- A failed notification is visible.
- The log surface does not block the UI thread when it opens.
- The guard is wired, self-testing, and fails on an injected violation.

## 14. Stop conditions

Report rather than improvise when:

- The daemon does not expose the research effect the frontend's local service was standing in for. This milestone stops at that item and reports the daemon-side gap; it does not keep the ambient-root read.
- Containing the diff reader's path would break a legitimate consumer that reads a path outside the workspace, such as a global agent definition. That consumer must be moved to a daemon-authorized read, which is a separate milestone.
- The refusal messages would need a new user-facing surface — a new dialog, a new command or a new toast disposition. The toast disposition manifest is orchestrator-owned; report the need rather than editing it.
- Registering the plugin command's task would change the plugin runtime's own cancellation contract.

## 15. Closure evidence required

A closure record at `plans/closure/tui-surface-correctness-and-usability/003-status.md` with: the requirement-to-evidence matrix over §13; the code fixes with their symbols; the daemon-side gap, if the research item stopped; the guard's output and self-test output; the live receipt files; the invariant review; the unresolved findings; and the roadmap and registry dispositions.

## 16. Handoff notes

- The research item is the one that can stop. Do not let the rest of the milestone wait on it: the other items land independently.
- The picker fix touches two call sites that compute the same thing; if one of them belongs to another milestone's owner, coordinate rather than change its semantics.
- The log tail's loading state is a new visible state; it needs a receipt, not just a unit test.
- The manifest rule applies: if a new toast is needed, report it; the toast disposition manifest is not this milestone's to edit.

## Source verification

Verified 2026-12-03 against `06c339673`: `commands/goals.rs`, `commands/tasks.rs`, `commands/session_selection.rs`, `commands/plugins.rs`, `commands/change_review.rs`, `commands/research.rs`, `app/input.rs`, `app/modal.rs`, `app/mod.rs`'s pick and open paths, `runtime/command_dispatch.rs`, `file_diff.rs`, `commands/diagnostics.rs`'s logs dispatch and `commands/panels.rs`'s logs panel were read directly. No `cargo` command was run for this plan; every verdict is source-reasoned.
