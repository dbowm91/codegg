# ADR-0080 — Daemon-effect command scope names the bound workspace, not only the session

Status: **accepted** — 2026-12-04, on the decision owner's instruction to accept it as written. This supersedes the proposed state recorded on the Decision owners line.
Date: 2026-12-04
Decision owners: David Bowman (owner). The requirement is owner-stated; the mechanism below is proposed and MUST be accepted before Milestone C001 is handed off.
Related specification sections: `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`, `plans/000-long-term-specification.md#25-tui-target-behavior`, `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`
Affected subsystem roadmaps: `plans/subsystems/sessionless-workspace-authority-corrective-addendum.md`
Amends: `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` — the ownership of command *execution* is unchanged; this ADR changes what a caller may put in the scope and what the daemon may conclude from an absent session.
Supersedes: nothing.

## Context

ADR-0052 made the daemon the only executor of a daemon-effect command: the frontend sends `command.execute` with a `CommandCatalogScopeDto`, and the daemon re-authorizes the inner request against its own operation.

The scope carries `project_id`, `workspace_id` and `session_id`. The frontend derives it in `crate::command_route::scope_for`, which reads `app.session_state.session` — the **attached session**:

```rust
pub fn scope_for(app: &crate::app::App) -> CommandCatalogScopeDto {
    let session = app.session_state.session.as_ref();
    CommandCatalogScopeDto {
        project_id: session.map(|s| s.project_id.clone()).unwrap_or_default(),
        workspace_id: session.and_then(|s| s.workspace_id.clone()).unwrap_or_default(),
        session_id: session.map(|s| s.id.clone()),
    }
}
```

Its doc comment states the consequence as intended: "A command the user runs with no session attached has no project or workspace to name, and the scope says so with empty identities".

The daemon resolves the scope in `crate::core::daemon_commands::command_workspace_root`, which parses both identities and, on any failure, returns an **empty** `PathBuf` — the reason is discarded at the source. With no injected run store, an empty root produces `REFUSAL_RUN_STORE_UNAVAILABLE`: "the command's workspace could not be resolved, so its run cannot be recorded".

The frontend nevertheless holds a valid binding. `App::bootstrap_launch_project_context` registers the launch directory through `ensure_bound_project_context` and stores the daemon-assigned identities on the **active project tab** via `ProjectTabs::set_active_identities`. The scope reader and the bootstrap writer use two different stores, so the identity exists and is not sent.

The observable result, before any session exists:

- `Runtime policy: Policy preference read failed (run_store_unavailable): the command's workspace could not be resolved, so its run cannot be recorded` at first launch;
- the same `run_store_unavailable` refusal on the team list and, in the task view, on the task list;
- **a different** refusal at the same moment on the sessions list: `Session list failed (project_context_required): general error: invalid_project_context: project/workspace context is not executable`, raised by `src/server/scope.rs::require_explicit_project` on the HTTP project-scope route. It is a sibling manifestation of the same empty-scope class, not the same code, and the corrective line must treat the two routes as two findings;
- `Cannot list files: session workspace is being resolved; wait before starting new work. Select a project tab first.`;
- a Git block that reports `not a git repo` for a directory that is a git repository;
- consequently every **daemon-effect command** refuses, and the surfaces built on one are unavailable.

The boundary is uneven, which is why the symptom looks arbitrary rather than systematic. `App::project_execution_context` resolves the caller's workspace from the **active project tab** (`resolve_active_execution_context(&self.project_tabs)`) and gates only on an in-flight session activation, so the surfaces built on it need no session. The panel fill gates are themselves heterogeneous: `crates/codegg-tui/src/commands/panels.rs` refuses `Goal` and `Control` with `no active session` and `Collaborators` with `no active project`, each on a different condition. And `command.execute` — the path the policy read, the team list, the task list and the sessions list all take — resolves through the **session**. A frontend in which one panel opens and the policy read fails is therefore exactly what this codebase produces.

This is not speculative. It was reproduced on 2026-12-04 against the installed 0.1.0 binary, launched in a directory the daemon had never seen, with a fresh daemon home and no manifest: the ERROR dialog appears before any input. The same error is visible in the owner's live environment and was recorded twice in earlier closure evidence — `plans/closure/tui-workspace-and-panel-surface-corrective/m009-m010-receipt.md` and the three `m005-*` receipts of the legibility line — and each time treated as an artefact of an isolated lane rather than as the first-launch experience.

What this ADR does **not** establish is that the same empty scope is why the owner reports model calls failing in a new directory. That is a separate claim, it is plausible and unproven, and the corrective line carries it as its own milestone with an end-to-end experiment rather than as a consequence this ADR may assume.

## Decision drivers

1. The owner's requirement, stated in `agentfindings.md`, that CodeGG "MUST be able to operate without needing to start a chat with a model just to use" the IDE surfaces, and that opening CodeGG in a directory grants file, editor and terminal use immediately.
2. Fail-closed authorization is a property of *authorization*, not of *resolution*. A daemon that cannot name a workspace must refuse the operation, but it must not be unable to name a workspace the caller legitimately holds.
3. A path is a locator, not an identity (ADR-0033). The daemon must never accept a caller-supplied directory in an identity field.
4. A session is a conversational artifact. Requiring one in order to read a policy or list files makes the conversation a precondition for the IDE, which is the defect under review.

## Considered options

### Option A — status quo: session-only scope

Keep `scope_for` reading the session and require a session before daemon-effect commands work.

Benefit: no change; the empty scope is already tested.
Cost and failure mode: the product cannot be used as an IDE without a model. Every read that opens a run is refused with the same message, which names neither the missing binding nor the missing session. Rejected: this is the defect the owner reported, and its premise contradicts decision driver 1.

### Option B — scope names the bound workspace; the session narrows it

`scope_for` reads the active project tab's `project_id` and `workspace_id`. When a session is attached, `session_id` is still sent and the session's own binding remains authoritative for anything that genuinely acts on a session.

Benefit: the frontend sends identity the daemon itself assigned; nothing is guessed; a command that needs a session still refuses, but with `REFUSAL_NO_SESSION`, which already exists and says the true thing.
Cost: two sources of truth must be ordered explicitly, and the ordering must be tested. Accepted.

### Option C — send the directory and let the daemon resolve it

Benefit: no tab state needed.
Cost and failure mode: a locator in an identity field. `ProjectContextResolver::resolve_directory` looks up a catalog entry and does not register on a miss, so an unregistered directory still fails — with a worse message. For a remote attach it would let one machine name a path on another. Rejected: it re-litigates ADR-0033 for no gain over Option B.

### Option D — create a session at startup so a scope always exists

Benefit: smallest code change; the scope reader stays as it is.
Cost and failure mode: a session per launch, which the owner explicitly forbids ("opening codeg several times in a directory must not cause a flood of new sessions"), and which makes every IDE use mint a conversational artifact. It also puts the cart before the horse: the session is what needs a workspace, not the reverse. Rejected.

## Decision

1. **The command scope names the caller's bound workspace.** `scope_for` derives `project_id` and `workspace_id` from the active project tab's daemon-assigned binding. `session_id` stays optional and is sent whenever a session is attached.
2. **The session, when present, is the narrowing identity.** A form that acts on a session uses the session's binding; a form that acts on the workspace uses the tab's. Where the two disagree, the session wins for session-scoped work and the disagreement is a logged diagnostic, never a silent pick.
3. **An absent session is not a resolution failure.** A daemon-effect command that requires a session refuses with `REFUSAL_NO_SESSION`. `REFUSAL_RUN_STORE_UNAVAILABLE` is reserved for a workspace that is genuinely unbound or unresolvable.
4. **Resolution failure must keep its reason.** `command_workspace_root` distinguishes "no binding" from "binding failed" and carries the resolver's error into the refusal message, instead of discarding it into an empty `PathBuf`.
5. **Naming a workspace is not authorization.** The daemon re-authorizes the inner request under its own capability (ADR-0052, unchanged). A tab's identities originate in `ensure_bound_project_context` — a daemon registration — and are never parsed from user text.

## Consequences

Positive:

- the policy read, the team list, the task list, the session list and the Files panel stop refusing before the first session;
- the IDE surfaces become usable with no model in the loop, which is the stated requirement;
- a refusal names what is actually missing, so the next defect is diagnosable from the message;
- one frontend reader serves every daemon-effect command, so the fix is a single seam rather than per-panel gating.

Negative:

- two identity stores now feed one scope, and their ordering must be tested and documented;
- an existing test or fixture that asserts an empty scope for a sessionless command will have to be rewritten, and the rewrite must quote the old and new expectation;
- the `not a git repo` message and the Files refusal become wrong statements rather than harmless ones, so the vocabulary work in the sibling presentation line becomes mandatory rather than cosmetic.

Neutral:

- the wire shape is unchanged: `CommandCatalogScopeDto` already carries all three fields;
- no storage, no migration, no new `CoreRequest`, no catalog change.

## Compatibility and migration

The wire contract does not change, so an older frontend and a newer daemon remain compatible in both directions. The behavioural change is which refusal an unbound caller receives, and it affects only callers that pass an empty `project_id`/`workspace_id` with no session — that is, the case this ADR exists to end. No stored data is reinterpreted: the tab's identities are the daemon's own, recorded at registration.

## Security and reliability implications

- The daemon still refuses an operation it cannot audit: no run store and no resolvable workspace still refuses.
- The daemon still re-authorizes the inner request; naming a project in the scope grants nothing on its own.
- A remote attach keeps the existing gate: `bootstrap_launch_project_context` registers the *frontend's own* launch directory, never a client-supplied path.
- Concurrency: the tab binding is written once at startup and on project open; a command issued mid-bootstrap is the remaining race, and it must be made observable (a typed `workspace_unresolved` reason) rather than indistinguishable from a permanent failure.

## Verification

- a unit test that `scope_for` reads the active tab's identities when no session is attached;
- an integration test that a daemon-effect command (the policy read) succeeds with no session in a freshly registered directory;
- a negative test that an unbound tab still refuses, with `run_store_unavailable` and the resolver's reason in the message;
- a negative test that a session-scoped form with no session refuses with `no_session`;
- the existing `REFUSAL_RUN_STORE_UNAVAILABLE` pins in `src/core/daemon_commands.rs` and `tests/core_daemon/command_catalog_m007d.inc` remain green, or their expectations are rewritten with old and new quoted in the commit message.

## Supersession

None. If a later decision makes the workspace binding daemon-derived rather than frontend-held, this ADR is superseded by that decision and not edited.
