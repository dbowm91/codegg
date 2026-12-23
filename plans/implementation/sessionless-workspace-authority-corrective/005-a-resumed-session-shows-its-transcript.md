# Sessionless Workspace Authority Milestone C005 — A resumed session shows its transcript

Status: implemented — closed; closure record `plans/closure/sessionless-workspace-authority-corrective/005-status.md`.

Repository baseline: `1c40b84cb` (branch `feat-auto-20261128-eff72923`).

Source roadmap:

- `plans/subsystems/sessionless-workspace-authority-corrective-addendum.md#7-milestones` (C005)

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`

Applicable ADRs:

- None. This is a read path's correctness, not a decision.

Primary class: capability

## 1. Objective

Reopening CodeGG and opening the last session restores its messages, with a live receipt: submit a turn, close the TUI, reopen, open the session, see the turn.

## 2. Why this milestone is plannable now

Two load paths exist and were read at `1c40b84cb`; the three candidate causes are named and mutually exclusive. The milestone's first work package decides which holds rather than guessing.

## 3. Current implementation evidence

- `App::load_messages_via_core` (`crates/codegg-tui/src/app/mod.rs`) sends `CoreRequest::SessionMessagesLoad { session_id }` and converts `CoreResponse::SessionMessages` through `dtos_to_messages`, returning an error for a core error or an unexpected response.
- The spawned path in `crates/codegg-tui/src/commands/sessions.rs` (task name `load_session_messages`) sends the same request and returns `TuiCommand::SessionMessagesLoaded { request_id, session_id, messages, error }`, reporting an unavailable core as an error rather than an empty success.
- `crates/codegg-tui/src/runtime/command_dispatch.rs` applies it through `apply_session_messages_loaded`.
- `crates/codegg-tui/src/lib.rs` already tests the apply path: a stale error is ignored, an error preserves the old messages, and the new/old session cases assert request-id and session-id guards.
- The addendum's three candidates: the load never completed, a guard dropped the completion, or the daemon returned zero rows. **Unresolved.**

## 4. Invariants that must not regress

- An error never replaces the transcript with an empty one.
- A stale completion (wrong request or session id) is ignored.
- A session switch does not apply the previous session's messages.
- The daemon owns the rows; the frontend does not fabricate a transcript.
- No guard weakened, no test `#[ignore]`d, no `#[allow]`/`#[expect]` added.

## 5. Scope

### In scope

- The reproduction and the instrumented determination.
- The fix for whichever candidate holds, on the frontend side.
- The live receipt.

### Explicitly out of scope

- Cross-restart scroll position and selection (the sibling presentation line).
- The transcript's rendering and formatting.
- A new storage format or a protocol field.

## 6. Required production changes

The change depends on the determination:

- **Load never completed.** Fix the spawn or the request id; the completion must arrive.
- **A guard dropped it.** Fix the guard's condition; the existing tests are the model, not the target of a rewrite.
- **The daemon returned zero rows.** Stop: that is a daemon-side finding and needs its own owner. The milestone records it and does not paper over it with an empty transcript.

## 7. Ordered work packages

### Work package A — Reproduce

Intent: see the failure before explaining it.

Required changes: none. On an isolated lane, submit a turn, close the TUI, reopen, open the session. Capture the frames and the daemon's response.

Acceptance evidence: the receipt of the failure, with the session id and the request id.

### Work package B — Determine which candidate holds

Intent: name the cause.

Required changes: none. Instrument the spawn, the guard and the daemon response for one cycle.

Acceptance evidence: the cause named in the closure record, with the evidence that excludes the other two.

### Work package C — Fix the frontend cause

Intent: the transcript appears.

Required changes: the fix for the candidate that holds, plus a regression test at the same seam.

Acceptance evidence: a test that a load completion applies to an empty reopened session; the live receipt showing the turn.

### Work package D — Receipt and closure

Intent: prove the user's path.

Required changes: the same cycle as A, now showing the turn.

Acceptance evidence: the frames stored under the closure record.

## 8. Failure, cancellation, restart, and contention semantics

- A load that fails shows the reason; it does not present an empty transcript as a session with no messages.
- A second load for the same session replaces the first rather than appending duplicates.
- A load that completes after the user has switched sessions is ignored by the session-id guard.
- Closing the TUI mid-load does not leave a persisted half-applied transcript.

## 9. Compatibility and migration

No storage or protocol change. The request and response shapes are already in use.

## 10. Required tests

### Focused unit tests

- A completion applies to a reopened empty session.
- A stale completion is ignored (existing test, extended if needed).
- An error preserves the previous transcript (existing test).

### Integration tests

- The two-process cycle: submit, close, reopen, load.

### Negative tests

- A daemon error is shown, not swallowed into an empty transcript.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
rustfmt --edition 2021 --check <each changed file>
```

The implementer does not run `scripts/verify.sh`; the orchestrator runs `scripts/verify.sh quick` before the milestone is reported complete.

## 12. Documentation updates

- `architecture/tui.md` — the resume path, if the guard's rule is architectural.
- `docs/tui.md` — what reopening a session restores.

## 13. Acceptance criteria

1. A reopened session shows the turn that produced it.
2. The cause is named, and the other two candidates are excluded with evidence.
3. An error is visible, never an empty transcript.
4. A stale completion is ignored.
5. `quick` passes.

## 14. Stop conditions

Stop and report rather than improvise when:

- the daemon returns zero rows for a session that has messages;
- the fix requires a new protocol field;
- the existing guards cannot distinguish a reopened session from a stale one.

## 15. Closure evidence required

- The failure receipt and the success receipt.
- The cause and the exclusions.
- `quick` result, labelled as run or not run.

## 16. Handoff notes

- Two load paths exist. Instrument both; a fix in the wrong one will look correct and change nothing.
- Do not treat an empty transcript as "the session had no messages" until the daemon's response is read.
