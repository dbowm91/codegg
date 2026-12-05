# Sessionless Workspace Authority Milestone C001 — The command scope names the bound workspace

Status: implemented — closed; closure record `plans/closure/sessionless-workspace-authority-corrective/001-status.md`.

Repository baseline: `1c40b84cb` (branch `feat-auto-20261128-eff72923`).

Source roadmap:

- `plans/subsystems/sessionless-workspace-authority-corrective-addendum.md#7-milestones` (C001)

Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#25-tui-target-behavior`

Applicable ADRs:

- ADR-0080 — accepted 2026-12-04. This milestone implements it, in full.
- ADR-0052 — the daemon executes and re-authorizes. Unchanged.
- ADR-0033 — a directory is a locator; identity is registered. The scope carries identities, never a path.

Primary class: invariant

## 1. Objective

`scope_for` derives `project_id` and `workspace_id` from the active project tab's daemon-assigned binding, and still sends `session_id` when a session is attached. The daemon distinguishes "nothing is bound" from "the binding could not be resolved" and carries the resolver's reason into the refusal.

## 2. Why this milestone is ready

ADR-0080 is accepted. Both stores exist and were read at `1c40b84cb`; no new protocol field, no storage change, and no catalog change is needed.

## 3. Current implementation evidence

**The reader.** `crates/codegg-tui/src/command_route.rs::scope_for` reads `app.session_state.session`, and its doc comment states the consequence as intended: "A command the user runs with no session attached has no project or workspace to name, and the scope says so with empty identities."

**The writer.** `App::bootstrap_launch_project_context` (`crates/codegg-tui/src/app/mod.rs`) registers the launch directory through `ensure_bound_project_context` and stores the returned identities on the active tab with `ProjectTabs::set_active_identities` (`crates/codegg-tui/src/app/state/project_tabs.rs`). The scope reader does not read this store.

**The daemon.** `src/core/daemon_commands.rs::command_workspace_root` returns an empty `PathBuf` on four paths: no context resolver, an unparsable `project_id`, an unparsable `workspace_id`, and a resolver error. The reason is discarded in all four.

**The refusals.** `REFUSAL_RUN_STORE_UNAVAILABLE` is defined at `src/core/daemon_commands.rs` and fired at two sites in that module; `REFUSAL_NO_SESSION` is defined beside it and already fires for a command that needs a session (the message is "this command needs a bound session").

**The tests.** `crates/codegg-tui/src/command_route_tests.rs` already calls `set_active_identities` in its fixtures, so a scope test can be written against the tab store without a session. The daemon pins live under `tests/core_daemon/` (for example `command_catalog_m007d.inc`).

## 4. Invariants that must not regress

- No path travels in an identity field. The tab's identities originate in `ensure_bound_project_context`; none is parsed from user text.
- Naming a workspace is not authorization. The daemon still re-authorizes the inner request (ADR-0052).
- No session is created to make a scope exist.
- A refusal keeps its reason.
- The wire shape is unchanged: `CommandCatalogScopeDto` already carries all three fields.
- No guard weakened, no test `#[ignore]`d, no `#[allow]`/`#[expect]` added. A test that pins the empty scope is rewritten, with old and new quoted.

## 5. Scope

### In scope

- `crates/codegg-tui/src/command_route.rs` — the scope reader and its doc comment.
- `src/core/daemon_commands.rs` — the resolver outcome and the refusal mapping.
- The tests that pin either.

### Explicitly out of scope

- The sessions list's separate `project_context_required` route (`src/server/scope.rs::require_explicit_project`). That is C002's, and it is verified separately.
- Registering a directory on a catalog miss.
- The run store's format, the scheduler, the writer fence.
- Any change to what a command does once its workspace resolves.

## 6. Required production changes

### Frontend or operator surface

- `scope_for` reads `project_id` and `workspace_id` from the active tab. `session_id` remains the attached session when there is one.
- When a session is attached and its binding disagrees with the tab's, the session wins for session-scoped work and the disagreement is a logged diagnostic, never a silent pick.

### Daemon behaviour

- `command_workspace_root` returns a typed outcome rather than an empty path: bound with a root, unbound, or unresolvable with the resolver's error.
- An absent session is not a resolution failure. A command that genuinely needs a session refuses with `REFUSAL_NO_SESSION`; `REFUSAL_RUN_STORE_UNAVAILABLE` is reserved for a workspace that is unbound or unresolvable, and its message names which.

### Documentation and static guards

- `architecture/workspace.md` records the scope rule; `architecture/tui.md` records the sessionless contract.
- No guard changes: this adds no command and no catalog entry.

## 7. Ordered work packages

### Work package A — Read the two stores and the resolver

Intent: know every caller before changing the reader.

Required changes: none. Read `scope_for`'s callers, `ProjectTabs::set_active_identities` and its call sites, `ensure_bound_project_context`, `command_workspace_root`'s four empty-return paths, and both refusal sites at `src/core/daemon_commands.rs` that fire `REFUSAL_RUN_STORE_UNAVAILABLE`.

Acceptance evidence: the caller table in the closure record.

### Work package B — The scope reads the tab

Intent: the identity exists and is sent.

Required changes: `scope_for` derives the two identities from `app.project_tabs`'s active binding; `session_id` stays as today. Update the doc comment that currently states the defect as intent.

Acceptance evidence: a unit test that `scope_for` reads the tab's identities with no session attached.

### Work package C — A typed resolution outcome

Intent: an empty path stops carrying a reason.

Required changes: replace the `PathBuf` return with an outcome that distinguishes bound, unbound and unresolvable, carrying the resolver's error in the last.

Acceptance evidence: a unit test per state; the resolver error preserved verbatim in the refusal.

### Work package D — The refusal mapping

Intent: the message names what is missing.

Required changes: an unbound or unresolvable workspace keeps `REFUSAL_RUN_STORE_UNAVAILABLE` with a message that says which; a session-scoped command with no session refuses with `REFUSAL_NO_SESSION`. The existing `REFUSAL_NO_SESSION` site is the model.

Acceptance evidence: a negative test per refusal, asserting the code and a reason substring.

### Work package E — Tests and rewritten pins

Intent: the old expectation is replaced deliberately.

Required changes: the unit and integration tests in §10; rewrite the pins that assert an empty scope or an unreasoned refusal, quoting old and new in the commit message.

Acceptance evidence: no test asserts the retired behaviour; the commit message carries both expectations.

### Work package F — The live receipt

Intent: first launch is usable.

Required changes: an isolated lane with a fresh daemon home and no manifest, launched in a directory the daemon has never seen, showing the policy read, the team list and the task list without `run_store_unavailable`.

Acceptance evidence: the receipt at 150x45 and 240x45.

## 8. Failure, cancellation, restart, and contention semantics

- A command issued while the bootstrap is in flight fails observably with a typed `workspace_unresolved` reason, not indistinguishably from a permanent failure.
- A tab whose binding was cleared returns to unbound rather than keeping a stale identity.
- Two tabs never share an identity; `set_active_identities` mutates only the active tab (its own test asserts this).
- The daemon never reads the process working directory.

## 9. Compatibility and migration

No wire change. An older frontend and a newer daemon remain compatible in both directions: only the refusal an unbound caller receives changes. No stored data is reinterpreted; the tab's identities are the daemon's own, recorded at registration.

## 10. Required tests

### Focused unit tests

- `scope_for` reads the active tab's identities with no session.
- `scope_for` still sends the session id when one is attached.
- `command_workspace_root` distinguishes bound, unbound and unresolvable, and preserves the resolver error.

### Integration tests

- The policy read succeeds with no session in a freshly registered directory.
- A session-scoped form with no session refuses with `no_session`.

### Negative tests

- An unbound tab refuses with `run_store_unavailable` **and** a reason.
- An unresolvable binding refuses with the resolver's reason, not a generic sentence.

### Migration and compatibility tests

- The existing `REFUSAL_RUN_STORE_UNAVAILABLE` pins under `tests/core_daemon/` pass, or are rewritten with old and new quoted.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib --locked
cargo test -p codegg --test core_daemon --locked
cargo test -p codegg --lib --locked
rustfmt --edition 2021 --check <each changed file>
```

The implementer does not run `scripts/verify.sh`; the orchestrator runs `scripts/verify.sh quick` before the milestone is reported complete.

## 12. Documentation updates

- `architecture/workspace.md` — the scope rule.
- `architecture/tui.md` — the sessionless contract.
- `docs/tui.md` — a user-facing sentence: opening a directory is enough to use the IDE surfaces.

## 13. Acceptance criteria

1. The policy read, the team list and the task list work at first launch with no session.
2. `scope_for` reads the tab, and still sends a session when one exists.
3. An unbound tab refuses with `run_store_unavailable` and a reason; a session form refuses with `no_session`.
4. The wire shape is unchanged.
5. The pins are green or rewritten with both expectations quoted.
6. `quick` passes.

## 14. Stop conditions

Stop and report rather than improvise when:

- a caller needs a workspace but has no active tab (the resolution is not this milestone's to invent);
- resolving the tab's identity would require parsing a path;
- a refusal site cannot distinguish the two states without a new protocol field;
- the change would let the daemon accept a caller-supplied directory.

## 15. Closure evidence required

- The caller table.
- The live receipt at 150x45 and 240x45.
- The tests, with the rewritten pins quoted old and new.
- `quick` result, labelled as run or not run.

## 16. Handoff notes

- The sessions list does **not** fail through this route. Do not claim it in this milestone's closure; C002 owns `require_explicit_project` and verifies it separately.
- The doc comment in `scope_for` currently describes the defect as intended behaviour. It must be rewritten in the same change, or the next reader will restore the defect.
- Keep the resolver lookup-only. Registering on a miss is ADR-0033's rejected option.
