# Sessionless Workspace Authority Milestone C003 — The terminal without a chat session

Status: implemented — closed; closure record `plans/closure/sessionless-workspace-authority-corrective/003-status.md`.

Repository baseline: `1c40b84cb` (branch `feat-auto-20261128-eff72923`).

Source roadmap:

- `plans/subsystems/sessionless-workspace-authority-corrective-addendum.md#7-milestones` (C003)

Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#25-tui-target-behavior`

Applicable ADRs:

- ADR-0080 — the workspace binding this milestone would build on.
- ADR-0052 — the daemon owns execution and re-authorization.

Primary class: capability

## 1. Objective

Decide, and if sanctioned implement, a terminal in the bound workspace with no chat session. If the decision is that the PTY stays session-owned, the milestone delivers a truthful refusal and closes "not pursued" with the reason recorded.

## 2. Why this milestone is blocked

Decision D2 — which authority owns the PTY when there is no session — is unanswered. This plan encodes both branches so the milestone can start the moment D2 is answered; it does not presume the answer.

## 3. Current implementation evidence

- `crates/codegg-tui/src/panels/terminal.rs` paints the terminal panel and its `NOR`/`INS` badge from a `typing` field.
- `crates/codegg-tui/src/commands/interactive_terminal.rs` owns the terminal operations, including `TerminalOperation::Detach` and the `CoreRequest::InteractiveProcessDetach { attachment_id }` round trip. Its own message for an unavailable detach is "cannot detach the terminal".
- The addendum states that the interactive terminal resolver requires an active session. The exact resolver symbol is read in work package A; this plan does not assert a name it has not read.
- The sessionless command scope (C001) gives the workspace; it gives no session and therefore no PTY owner. That gap is exactly D2.

## 4. Invariants that must not regress

- A terminal is never faked. If no PTY can be created, the panel says why.
- No session is created to obtain a PTY.
- The daemon remains the execution owner; a frontend cannot spawn the shell itself.
- An existing session-owned terminal keeps its behaviour.
- No guard weakened, no test `#[ignore]`d, no `#[allow]`/`#[expect]` added.

## 5. Scope

### In scope

- The D2 decision record.
- The terminal resolver and its ownership question.
- One of: a workspace-scoped PTY, or a truthful refusal with the reason.

### Explicitly out of scope

- Terminal multiplexing.
- Persistence across restart.
- The terminal's rendering, key handling or badge.
- The interactive terminal inside a chat session, which already works.

## 6. Required production changes

### Decision first

A short decision record states which authority owns the PTY, why, and what an unbound terminal does. It cites ADR-0052 for execution ownership and ADR-0080 for the workspace binding. If the answer is "a session remains required", the record is the milestone's main deliverable.

### If a workspace-scoped PTY is sanctioned

The resolver creates or attaches a PTY keyed on the bound workspace rather than a session, through the daemon. The panel's first paint shows the shell, not an instruction to press a key.

### If the PTY stays session-owned

The panel refuses with a sentence that names the missing thing (a session), and the addendum's C003 closes "not pursued" with that reason. No instruction to press a key remains.

### Documentation and static guards

- `architecture/tui.md` records the terminal's ownership.
- `docs/tui.md` tells a user what a terminal needs.

## 7. Ordered work packages

### Work package A — Read the resolver

Intent: know what actually requires a session.

Required changes: none. Read the terminal resolver, `terminal_core_client`, the attach/detach requests, and the panel's first paint.

Acceptance evidence: the dependency named precisely (which field, which request) in the decision record.

### Work package B — The D2 decision

Intent: the authority is chosen, not assumed.

Required changes: the decision record in §6.

Acceptance evidence: the record, with the owner's answer.

### Work package C — Implement the chosen branch

Intent: the behaviour matches the decision.

Required changes: either the workspace-keyed PTY or the truthful refusal.

Acceptance evidence: a test for the chosen branch; a live receipt.

### Work package D — Prove it

Intent: the receipt shows a shell or a truthful refusal.

Required changes: a `tui-test` lane at 150x45 in a freshly registered directory with no session.

Acceptance evidence: the receipt.

## 8. Failure, cancellation, restart, and contention semantics

- A PTY that dies is reported; the panel re-enters a not-attached state rather than showing a dead shell.
- Two frontends cannot own one PTY; the daemon serializes attachments.
- Closing the panel detaches without killing the process if the decision keeps the process alive; state which.
- A workspace switch with a live PTY detaches the old one; it does not silently retarget the shell.

## 9. Compatibility and migration

No schema change. If a workspace-keyed PTY is added, it is a new daemon request surface; an older frontend keeps the session-keyed path.

## 10. Required tests

### Focused unit tests

- The chosen branch's resolver outcome.
- The refusal names the missing thing.

### Integration tests

- A terminal in a bound workspace with no session (or the typed refusal).

### Negative tests

- An unbound workspace refuses without spawning.
- A detached PTY is not reported as attached.

### Render tests

- The panel's first paint in both branches.

## 11. Required verification commands

If code changes:

```bash
cargo test -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
rustfmt --edition 2021 --check <each changed file>
```

If the milestone closes "not pursued", the verification is the decision record and the refusal's render test; the orchestrator still runs `scripts/verify.sh quick` before the milestone is reported complete.

## 12. Documentation updates

- `architecture/tui.md` — terminal ownership.
- `docs/tui.md` — what a terminal needs.

## 13. Acceptance criteria

1. D2 is answered in a decision record.
2. Either a shell runs with no session, or the refusal names the missing session.
3. No session is created to obtain a PTY.
4. The panel's first paint never instructs the user to press a key to get a shell.
5. `quick` passes.

## 14. Stop conditions

Stop and report rather than improvise when:

- PTY creation requires a session id at the daemon boundary and adding a workspace-keyed request would change the protocol;
- the decision would let the frontend spawn the shell itself;
- an existing session-owned terminal would change behaviour for a sessionless one.

## 15. Closure evidence required

- The decision record.
- The live receipt (a shell or the refusal) at 150x45.
- `quick` result, labelled as run or not run.

## 16. Handoff notes

- Do not conflate this detach with process detachment. `InteractiveProcessDetach` releases an attachment; C006's question is whether a *run* survives the TUI, which is a different mechanism.
- If the answer is "a session remains required", the milestone is not a failure: a truthful refusal is the deliverable the owner asked for.
