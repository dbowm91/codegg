# Sessionless Workspace Authority Milestone C002 — Sessionless surfaces and truthful Git

Status: implemented — closed; closure record `plans/closure/sessionless-workspace-authority-corrective/002-status.md`.

Repository baseline: `1c40b84cb` (branch `feat-auto-20261128-eff72923`).

Source roadmap:

- `plans/subsystems/sessionless-workspace-authority-corrective-addendum.md#7-milestones` (C002)

Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#25-tui-target-behavior`

Applicable ADRs:

- ADR-0080 — names the sessions-list refusal as a second finding on a different route.
- ADR-0033 — a directory is a locator; identity is registered.

Primary class: capability

## 1. Objective

With C001 landed, opening CodeGG in a directory the daemon has never seen shows that directory's files, a Git block that never states an absence it did not probe, and a sessions list that loads — with no model in the loop. The sessions list is a separate route and is verified separately.

## 2. Why this milestone is plannable now

Its hard dependency is C001; the plan is written so it can be handed off the moment C001 closes. The evidence below is from `1c40b84cb` and does not depend on C001's shape except where stated.

## 3. Current implementation evidence

**The loading latch.** `App::project_execution_context` (`crates/codegg-tui/src/app/project_session.rs`) returns "session workspace is being resolved; wait before starting new work" whenever `dialog_state.session_activation_request.is_loading()`. The owner's frame shows that message with an empty tree and no activation in flight, so either the request never completed or the flag was never cleared. **Which one is work package A's finding, not this plan's conclusion.**

**The Git block.** `App::populate_session_panel` (`crates/codegg-tui/src/app/render.rs`) sets Git state only inside `if let Some(ref sess) = self.session_state.session`. With no session the sidebar keeps its default, and `crates/codegg-tui/src/components/sidebar.rs` renders the literal "not a git repo" — while a comment in the same file already says a probe in flight must not print it. The renderer therefore has more states than the populator supplies.

**The existing test.** `crates/codegg-tui/tests/tui_render/tui_usability_fixes.inc::sidebar_distinguishes_loading_failure_and_absence` sets fields directly. It must be extended to drive the probe, not just the fields.

**The Files panel.** `crates/codegg-tui/src/commands/file_tree.rs::rebuild` is the daemon-backed listing path, with tests for a missing command channel and a remote-only root. Whether the panel calls it without a session is part of work package A.

**The second route.** ADR-0080 records the sessions list failing with `project_context_required`, carrying `invalid_project_context: project/workspace context is not executable`, raised by `src/server/scope.rs::require_explicit_project`. It is a different code path from `command.execute` and no other milestone owns it.

## 4. Invariants that must not regress

- An absence is stated only after a probe. "Not a git repo" is a claim about the world.
- No path travels in an identity field.
- The two routes are verified separately: a green command-scope test is not evidence for the sessions list.
- A panel whose load failed shows the reason, not an empty state.
- No guard weakened, no test `#[ignore]`d, no `#[allow]`/`#[expect]` added. The sidebar test is extended, not replaced.

## 5. Scope

### In scope

- The loading latch in `app/project_session.rs`.
- `populate_session_panel` and the sidebar's Git states.
- The Files panel's sessionless listing path.
- `src/server/scope.rs::require_explicit_project` and the sessions-list route.
- The tests and live receipts.

### Explicitly out of scope

- The interactive terminal (C003).
- Live panel data during a run (C004).
- The resume transcript (C005).
- The wording of absence on surfaces that already have a resolved workspace (B001).
- Registering a directory on a miss.

## 6. Required production changes

### Frontend or operator surface

- The latch is cleared on completion and on failure, and a failed activation says why. A command issued mid-bootstrap fails with a typed unresolved reason, not a permanent-looking sentence.
- The Git block has explicit states — loading, probed-with-repository, probed-without-repository, failed-with-reason, and not-yet-probed — and the renderer picks one sentence per state.
- The Files panel lists the bound workspace without a session.

### Daemon behaviour

- The sessions-list route accepts the same bound workspace the command scope names, and refuses a genuinely unbound caller with the same distinction C001 introduces.

### Documentation and static guards

- `architecture/workspace.md` and `architecture/tui.md` carry the sessionless contract; `docs/tui.md` tells a user what the Git block's states mean.

## 7. Ordered work packages

### Work package A — Establish the latch's cause

Intent: name the defect before changing it.

Required changes: none. Trace every set and clear of `session_activation_request`; reproduce the owner's frame on an isolated lane; read `populate_session_panel`'s Git branch and the sidebar's state enum; read `src/server/scope.rs::require_explicit_project` end to end.

Acceptance evidence: the cause named in the closure record, with the frame that shows it.

### Work package B — The latch

Intent: a resolved workspace is not "being resolved".

Required changes: clear on completion and failure; carry a typed reason for a failure. If the latch is never armed, delete it rather than adding a timer.

Acceptance evidence: a unit test per transition; a live receipt of a fresh launch with no latch message.

### Work package C — Truthful Git states

Intent: never state an absence that was not probed.

Required changes: `populate_session_panel` supplies the probe state even with no session; the sidebar renderer maps each state to one sentence. "Not a git repo" appears only for a probed, negative result.

Acceptance evidence: a render test per state, including not-yet-probed; the existing sidebar test extended to drive the probe.

### Work package D — Files without a session

Intent: the tree lists the bound workspace.

Required changes: the sessionless path calls the existing daemon-backed listing; if it cannot, the panel shows the reason rather than the loading sentence.

Acceptance evidence: a live receipt at 150x45 and 240x45 showing a listed tree in an unseen directory.

### Work package E — The sessions-list route

Intent: the second finding is fixed and proven separately.

Required changes: the route accepts the bound workspace and refuses an unbound caller with a typed reason; no path in an identity field.

Acceptance evidence: an integration test for the route with no session; a negative test for an unbound caller; a live receipt of the list.

### Work package F — Tests and receipts

Intent: prove the whole milestone.

Required changes: §10's tests and §15's receipts.

Acceptance evidence: both stored.

## 8. Failure, cancellation, restart, and contention semantics

- A probe that fails shows the reason and can be retried; a retry re-enters loading.
- A workspace that is unbound after a tab switch returns to not-yet-probed, not to the previous repository's state.
- Two panels reading one binding cannot disagree; the binding is read from one place.
- A sessions-list request issued mid-bootstrap fails observably, not silently.

## 9. Compatibility and migration

No schema change and no stored reinterpretation. The wire shape of the sessions-list route is unchanged; only what a bound caller may name is.

## 10. Required tests

### Focused unit tests

- The latch clears on completion and on failure.
- Each Git state renders its own sentence.
- Not-yet-probed is not "not a git repo".

### Integration tests

- The Files panel lists without a session.
- The sessions-list route loads with no session in a freshly registered directory.

### Negative tests

- An unbound caller refuses on both routes, with distinct reasons.
- A failed probe shows the reason and is retryable.

### Render tests

- The sidebar at 150x45 and 240x45 in each Git state.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
cargo test -p codegg --test core_daemon --locked
rustfmt --edition 2021 --check <each changed file>
```

The implementer does not run `scripts/verify.sh`; the orchestrator runs `scripts/verify.sh quick` before the milestone is reported complete.

## 12. Documentation updates

- `architecture/workspace.md` — the sessionless contract and the two routes.
- `architecture/tui.md` — the Git states and the latch.
- `docs/tui.md` — what the Git block's states mean.

## 13. Acceptance criteria

1. A fresh launch shows files and a truthful Git block with no session.
2. "Not a git repo" appears only after a probe.
3. The sessions list loads, verified separately from the command route.
4. The latch's cause is named, and the sentence no longer appears without an activation in flight.
5. The extended sidebar test drives the probe.
6. `quick` passes.

## 14. Stop conditions

Stop and report rather than improvise when:

- the latch cannot be cleared without a session (then C001's contract is incomplete and this milestone stops);
- the Git probe needs a root the panel does not receive (record the missing root, do not read process cwd);
- the sessions-list route requires a protocol change;
- a failed probe cannot be distinguished from a negative probe without new data.

## 15. Closure evidence required

- The latch cause.
- Live receipts at 150x45 and 240x45: files, each Git state, the sessions list.
- The extended test with old and new quoted.
- `quick` result, labelled as run or not run.

## 16. Handoff notes

- The two routes are the whole risk. Fixing the command scope and reporting the sessions list fixed is the exact mistake ADR-0080 warns about.
- The sidebar comment already knows a probe in flight must not print "not a git repo"; the populator is what fails to supply the state.
- Do not re-scope the listing to make the tree non-empty. An empty directory is a truthful empty state.
