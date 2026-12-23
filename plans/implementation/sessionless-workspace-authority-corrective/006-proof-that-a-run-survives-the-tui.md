# Sessionless Workspace Authority Milestone C006 — Proof that a run survives the TUI

Status: implemented — closed; closure record `plans/closure/sessionless-workspace-authority-corrective/006-status.md`.

Repository baseline: `1c40b84cb` (branch `feat-auto-20261128-eff72923`).

Source roadmap:

- `plans/subsystems/sessionless-workspace-authority-corrective-addendum.md#7-milestones` (C006)

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`

Applicable ADRs:

- ADR-0001 — the daemon and scheduler are the sole authority for durable work. This milestone proves the property rather than changing it.

Primary class: capability

## 1. Objective

Prove, with stored evidence, that closing the TUI does not abort an accepted turn and that reopening shows the run still working — or record the defect that it does.

## 2. Why this milestone is ready

No dependency. It is an operational proof against the existing daemon, and its value is the receipt, not a code change.

## 3. Current implementation evidence

- The daemon keeps a run store: `REFUSAL_RUN_STORE_UNAVAILABLE` in `src/core/daemon_commands.rs` exists precisely because a command's run cannot be recorded without one.
- The TUI's terminal detach (`CoreRequest::InteractiveProcessDetach`) releases an interactive attachment. It is **not** the mechanism this milestone tests; a run's survival is a daemon property.
- The frontend's close path — what it sends, and whether the daemon treats a client disconnect as a cancellation — was **not read** in the planning pass. Work package A reads it and names it in the closure record.

## 4. Invariants that must not regress

- A detach is not a cancel.
- The proof uses an isolated lane: its own daemon home, its own workspace, and no other session that could be confused with the run.
- The receipt stores the daemon's run record and the frames; a screenshot alone is not proof.
- No production code changes to make the proof pass. If the property does not hold, that is the finding.

## 5. Scope

### In scope

- The two-process cycle and its scripted driver.
- The stored receipt.
- The named detach path.

### Explicitly out of scope

- Reattaching live progress to a reopened frontend, unless the receipt shows it is absent (then it is recorded as a follow-up, not implemented here).
- Scheduler admission, run-store format, writer fencing.
- Interactive terminal attachments.

## 6. Required production changes

None expected. If the proof fails, the milestone records the defect and stops; a fix is a separate milestone with its own evidence.

## 7. Ordered work packages

### Work package A — Read the close path

Intent: know what the frontend sends and what the daemon does with it.

Required changes: none. Read the TUI's shutdown path and the daemon's handling of a disconnected client; identify where a turn's ownership lives after the client goes away.

Acceptance evidence: the path named, with the symbol, in the closure record.

### Work package B — The scripted cycle

Intent: make the proof repeatable.

Required changes: a script that starts an isolated daemon lane, starts a turn that takes longer than the detach, closes the TUI, reopens it, and observes the run's progress and completion. The script may live under the closure directory; it is not wired into `quick`.

Acceptance evidence: the script and its output.

### Work package C — Capture

Intent: the evidence is durable.

Required changes: frames at the close and the reopen, plus the daemon's run record for the same run.

Acceptance evidence: the receipt under `plans/closure/sessionless-workspace-authority-corrective/receipts/`.

### Work package D — Report

Intent: the conclusion is explicit.

Required changes: either "the run survived, here is the record" or "closing the TUI cancelled the run at <path>", with the follow-up named.

Acceptance evidence: the closure record.

## 8. Failure, cancellation, restart, and contention semantics

- The run must be observed before the close and after the reopen; a single frame proves nothing.
- The lane must not share a daemon home with the operator's live sessions.
- If the close is graceful and the reopen is a new attach, the receipt says which.
- A run that completes during the close is still proof only if its record shows the same run id.

## 9. Compatibility and migration

None. Operational.

## 10. Required tests

No new unit tests. The proof is the receipt:

- the run id before the close and after the reopen;
- the run's state and progress at both points;
- the completion, if it occurs inside the observation window.

## 11. Required verification commands

No code change. The orchestrator runs `scripts/verify.sh quick` before the milestone is reported complete, so the tree's state is known even though this milestone adds no code.

## 12. Documentation updates

- `architecture/tui.md` — the detach-versus-cancel contract, if the read establishes one.
- `docs/tui.md` — a user-facing sentence that closing the window does not stop a run.

## 13. Acceptance criteria

1. The same run id is observed before the close and after the reopen.
2. The run makes progress while the TUI is closed.
3. The detach path is named.
4. The receipt is stored.
5. If the property fails, the defect and its owner are recorded instead of a workaround.

## 14. Stop conditions

Stop and report rather than improvise when:

- closing the TUI cancels the run — record it, do not add a keep-alive;
- the lane cannot be isolated from the live daemon;
- the run record cannot be read without a new protocol surface.

## 15. Closure evidence required

- The script.
- The frames and the run record for the same run id.
- The named detach path.
- The conclusion, positive or negative.

## 16. Handoff notes

- `InteractiveProcessDetach` is not this. Do not cite it as the run-detach path.
- The proof is the run record, not a screenshot. A reopened TUI that merely shows a session is not evidence the turn survived.
- If the property already holds, say so with the receipt and close; do not add machinery to "make sure".
