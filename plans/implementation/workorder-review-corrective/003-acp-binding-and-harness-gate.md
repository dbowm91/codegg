# Workorder Review Corrective Milestone R003 — ACP Connection-Bound Sessions and Harness Gate

Status: ready for handoff

Repository baseline: `bbd7fb55b`

Source roadmap:

- `plans/subsystems/workorder-review-corrective-addendum.md#milestone-r003--acp-connection-bound-sessions-and-harness-gate`

Long-term requirements:

- `plans/000-long-term-specification.md#23-acp-boundary`
- `plans/000-long-term-specification.md#27-security-requirements`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`
- `plans/002-long-term-roadmap.md#phase-13-acp-adapter`

Applicable ADRs:

- None. The correction enforces the existing connection-local session model, the existing `-32602` invalid-params code, and the existing `MAX_ACP_SESSIONS` cap.

Primary class: capability correctness and security boundary

## 1. Objective

Enforce that an ACP session is used only by the connection that created, loaded, or resumed it; enforce the session cap on `session/load` and `session/resume`; unsubscribe a previous binding before rebinding; and point the harness candidate gate at the real ACP test target and fixture.

## 2. Why this milestone is ready

The Workorder 9 Goal 1 audit confirmed these defects in Workorder 8. The session map, cap, subscription helper, `ProjectionUnsubscribe` request, and close-time unsubscribe pattern all exist; the real ACP fixture `crates/codegg-cli/tests/cli_protocols/acp_stdio.inc` and the `cli_protocols` target exist.

## 3. Current implementation evidence

- `src/acp.rs` defines `MAX_ACP_SESSIONS` and enforces it in the `session/new` arm with a `-32602` error, but the `session/load` and `session/resume` arm does not check the cap and inserts into `sessions` unconditionally.
- `session/set_mode` refuses an unbound session with `-32602 "session is not bound to this ACP connection"`. `session/prompt` parses `session_id` and submits a turn without checking `sessions.contains_key(&sid)`.
- The `session/load`/`session/resume` arm creates a new `subscribe` result and inserts a new `SessionBinding` over any existing binding for the same `sid`; it never unsubscribes the previous binding's `subscription_id`. `session/close` removes a binding and sends `CoreRequest::ProjectionUnsubscribe` for its `subscription_id`; the shutdown cleanup loops all remaining bindings. Rebinding leaks the old projection subscription.
- `dev/harness_lab/improve.py` `CANDIDATE_GATE_SEQUENCE` names `cargo test -p codegg --test ide_protocols -- acp_stdio --test-threads=1`; `dev/harness_lab/tests/test_improve.py` expects `tests/ide_protocols/acp_stdio.inc`. The actual fixture is `crates/codegg-cli/tests/cli_protocols/acp_stdio.inc`, and the ACP test target is `codegg-cli`'s `cli_protocols` family.

## 4. Invariants that must not regress

- One ACP connection never controls another connection's session; `session/set_mode`, `session/prompt`, `session/cancel`, `session/close`, and any new check use the same connection-local `sessions` map.
- `session/new` keeps its existing cap refusal and existing response shape.
- Every binding owns at most one live projection subscription; close and shutdown unsubscribe every remaining binding.
- The existing error codes stay `-32602` for invalid params/unknown binding and `-32000` for an already-active prompt.
- The harness gate keeps its build-before-test order and its correction path; only the wrong target/fixture is corrected.

## 5. Scope

### In scope

- `src/acp.rs` `session/prompt`, `session/load`, `session/resume`, and a small binding/unsubscribe helper used by both the load/resume rebind and close paths if that removes duplication.
- `dev/harness_lab/improve.py` `CANDIDATE_GATE_SEQUENCE`.
- `dev/harness_lab/tests/test_improve.py` gate assertions.
- Focused ACP unit tests and harness-lab unittest.

### Explicitly out of scope

- Live ACP `load`/`resume`/`close`/`cancel`/`authenticate` evidence against an external client; this remains a recorded limitation.
- Changing `MAX_ACP_SESSIONS`, adding per-connection quotas beyond the existing cap, or redesigning session identity.
- Permission bridge behavior, `session/list` order, or `session/set_mode` mode vocabulary.
- Removing the core session-event filter path; no protocol unsubscribe frame is added.

## 6. Required production changes

### Core/domain

- Keep the session map connection-local. Add one helper that removes/overwrites a `SessionBinding` and issues `CoreRequest::ProjectionUnsubscribe` for its old `subscription_id` when present, logging a debug-level failure like the close path.

### Storage and migrations

- None.

### Protocol and DTOs

- None; use existing `-32602` errors and `CoreRequest::ProjectionUnsubscribe`.

### Runtime and concurrency

- `session/prompt`: after parsing the session id and before any turn admission/submission, refuse an id not present in the connection `sessions` map with `-32602 "session is not bound to this ACP connection"` and continue. Do not call `ensure_client` or mutate `active`/turn state for a refused id.
- `session/load`/`session/resume`: parse the session id before the cap check; compute whether this id is already bound; refuse a new id when `sessions.len() >= MAX_ACP_SESSIONS` with the same `-32602` cap error as `session/new` (a rebind of an already-bound id does not increase the count and must not be refused by the cap). Do not issue `SessionLoad` for a refused request.
- On a successful load/resume subscription, if a previous binding exists for the same `sid`, unsubscribe its `subscription_id` before inserting the replacement binding. Do not remove the previous binding before the replacement subscription succeeds; if the replacement fails, the old binding remains usable.
- Keep `session/close` and shutdown cleanup unsubscribing current bindings; do not double-unsubscribe a replaced binding.

### Frontend or operator surface

- No new dialog, toast, or ACP error code. An invalid cross-connection prompt or over-cap load/resume receives the protocol error and no turn/session is created.

### Security and authorization

- This is the security boundary: a prompt for an unbound session must be refused before any core turn request. The check must use the same `sessions` map for all per-session methods; do not add a second connection-id field or weaken the existing ownership check.
- `session/load`/`resume` must enforce the cap before creating a core session/subscription; no resource allocation for a refused request.

### Documentation and static guards

- Update `architecture/acp.md` if it states session methods or cap scope, and its matching skill with it. Correct the harness gate test expectation at the same time. No new guard is required; the existing ACP tests carry the contract.

## 7. Ordered work packages

### Work package A — Connection-bound prompt and load/resume cap

Intent:

Close the cross-connection prompt and over-cap load/resume gaps.

Required changes:

- Add the unbound-session refusal in `session/prompt` before turn submission.
- Move session-id parsing before `ensure_client`/cap checks in the `session/load|resume` arm; add the cap refusal for a new id; allow a same-id rebind.
- Add focused tests: cross-connection `session/prompt` returns `-32602` and submits no turn; `session/load` and `session/resume` at the cap return `-32602`; an already-bound id still rebinds.

Acceptance evidence:

- The error code and message match `session/set_mode` for an unbound prompt; the cap error matches `session/new`; no turn or session is created on refusal.

### Work package B — Rebind subscription cleanup

Intent:

A successful rebind unsubscribes the previous projection subscription before replacing the binding.

Required changes:

- Add the shared binding/rebind helper and call it in the load/resume arm after the new subscription succeeds.
- Add a focused test that binds an id, rebinds it, and asserts the old `subscription_id` received `ProjectionUnsubscribe`; close and shutdown still unsubscribe current bindings once.

Acceptance evidence:

- Exactly one active binding and one live subscription remain after a rebind; failure of the replacement keeps the old binding.

### Work package C — Harness gate target and fixture

Intent:

The harness candidate gate runs the existing ACP test target and fixture.

Required changes:

- Replace the `ide_protocols`/codegg tuple in `CANDIDATE_GATE_SEQUENCE` with `cargo test -p codegg-cli --test cli_protocols -- acp` (retaining the existing serial flag if the target still requires it).
- Update the `dev/harness_lab/tests/test_improve.py` expectation to the new tuple and `crates/codegg-cli/tests/cli_protocols/acp_stdio.inc`.
- Run the harness-lab unittest.

Acceptance evidence:

- The gate tuple equals the corrected command, the fixture path exists, and the unittest passes.

## 8. Failure, cancellation, restart, and contention semantics

- A refused prompt or load/resume leaves `sessions`, `active`, and the core log unchanged.
- A replacement subscription failure leaves the old binding and subscription in place; no partial rebind.
- Concurrent load/resume on one connection for the same id cannot leave two live bindings: whichever completion inserts last unsubscribes the other; the cap check is based on the current map size.
- A connection shutdown unsubscribes all remaining bindings once, including after a rebind.

## 9. Compatibility and migration

No wire/schema change. Existing clients that use one session per connection see only the correct `-32602` refusals. The cap refusal message matches `session/new`'s existing wording. The harness gate changes only its own command; no ACP client contract changes.

## 10. Required tests

### Focused unit tests

- `session/prompt` with an id bound on another connection returns `-32602` and submits nothing.
- `session/load`/`resume` at `MAX_ACP_SESSIONS` returns `-32602`; a rebind of a bound id is allowed.
- A rebind unsubscribes the previous `subscription_id`; replacement failure keeps the old binding.

### Integration tests

- Two client connections with distinct sessions: connection B cannot prompt connection A's session; connection A still can.
- Fill a connection to the cap, then load/resume a new id and observe refusal; close one session and load the next succeeds.

### Restart and recovery tests

- After a connection reconnect (fresh session map), the cap counts zero and an old id is unbound until loaded again.

### Contention and cancellation tests

- A load/resume cancelled before its subscription completes leaves the old binding untouched; a concurrent close and rebind leaves at most one live subscription.

### Security and negative tests

- Unknown, empty, and cross-connection session ids all return `-32602` on prompt/load/resume; no `SessionLoad`/`TurnSubmit` core request is sent for a refused case.

### Migration and compatibility tests

- Existing `session/new`, `session/set_mode`, `session/close`, and permission bridge tests remain green; global session list and mode shapes unchanged.

## 11. Required verification commands

```bash
cargo test -p codegg --lib acp
cargo test -p codegg-cli --test cli_protocols acp
python3 -m unittest dev.harness_lab.tests.test_improve
scripts/verify.sh quick
```

Use the actual harness-lab unittest invocation for the repository at implementation time; do not claim a command that was not run.

## 12. Documentation updates

- Update `architecture/acp.md` and `.opencode/skills/server/SKILL.md` (or the matching ACP/connection skill) only if they state session cap scope or connection binding. Keep the update short and factual; add a dated source-verification line if the docs are touched.

## 13. Acceptance criteria

- Every per-session ACP method refuses an id that is not bound to this connection with `-32602`; no turn is submitted for an unbound prompt.
- `session/load` and `session/resume` enforce `MAX_ACP_SESSIONS` and do not allocate for a refused request; an existing id can be rebound.
- A successful rebind unsubscribes the previous subscription; close and shutdown still clean up every remaining binding.
- The harness candidate gate names and finds the real ACP target/fixture; focused tests and `scripts/verify.sh quick` pass.

## 14. Stop conditions

- The ACP connection does not expose a stable per-connection session map or the cap cannot be enforced without changing the protocol; stop and report.
- `ProjectionUnsubscribe` cannot be issued for a replaced binding without changing the subscription lifecycle; stop and report the contract conflict.
- The real ACP test target moves or `cli_protocols` does not contain the ACP fixture; stop and report rather than pointing the harness gate at another nonexistent target.
- A focused test shows that a cross-connection prompt is expected by a documented client contract; record the conflict before changing it.

## 15. Closure evidence required

Record the changed paths/symbols, the cross-connection prompt test, cap/rebind tests, unsubscribe assertions, the harness gate tuple and unittest result, exact focused command results, `scripts/verify.sh quick`, docs updated, and unverified live ACP evidence with reasons.

## 16. Handoff notes

- `session/new` enforces the cap at the top of its arm; reuse its exact message and `-32602` code for load/resume.
- The load/resume arm currently calls `ensure_client` before parsing the session id; move only what is necessary to check the cap before allocation.
- A rebind must not remove the old binding before the new subscription succeeds; use the close-time unsubscribe pattern (debug-level log on error).
- Do not mutate `MAX_ACP_SESSIONS` or the cap test in `src/acp.rs`; the cap is the contract.

## Source verification

2026-12-22 — re-read the `session/new` cap check, `session/set_mode` binding check, `session/prompt` arm, `session/load|resume` arm, `session/close` unsubscribe block, `MAX_ACP_SESSIONS`, `CANDIDATE_GATE_SEQUENCE`, and the harness-lab test expectation at `bbd7fb55b`. No Cargo, build, test, or formatting command was run during planning.
