# Workorder Review Corrective Milestone 003 — Closure Status

Status: **closed** (2026-12-22)

Source implementation plan:

- `plans/implementation/workorder-review-corrective/003-acp-binding-and-harness-gate.md`

Source subsystem roadmap:

- `plans/subsystems/workorder-review-corrective-addendum.md#12-milestone-status`

Repository baseline reviewed: `f0e063c8a` (HEAD; worktree carries the Workorder 9 Goal 2 changes).

Implementation commits or pull requests:

- Local Workorder 9 Goal 2 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

R003 is complete. ACP session controls are bound to the connection that created, loaded or resumed them. `session/prompt`, `session/cancel` and `session/close` refuse an unbound session id with `-32602` before any daemon attachment or turn submission. `session/load` and `session/resume` enforce `MAX_ACP_SESSIONS` for new ids only and rebind an existing id; a successful replacement subscribes the new projection before unsubscribing the previous one, and a failed replacement keeps the prior binding. The harness candidate gate names the real `cli_protocols` target and `acp_stdio.inc` fixture. Focused ACP tests (36 unit, 1 CLI protocol) and harness-lab tests (48, 2 skipped) pass, and `scripts/verify.sh quick` passed 151 guards, 0 failed.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Every per-session ACP method refuses an id not bound to this connection with `-32602`; no turn is submitted for an unbound prompt | helpers `session_id`, `session_binding_error`, `update_session_binding` in `src/acp.rs`; `prompt_rejects_a_session_bound_only_on_another_connection` | pass | Refusal precedes daemon attachment and turn submission |
| `session/load` and `session/resume` enforce `MAX_ACP_SESSIONS` and do not allocate for a refused request; an existing id can be rebound | `session_limit_error`, `update_session_binding`, `load_and_resume_cap_refuses_new_ids_but_allows_rebinding` | pass | Cap refusal reuses the existing `session/new` contract |
| A successful rebind unsubscribes the previous subscription; close and shutdown clean up every remaining binding | `rebind_and_close_unsubscribe_the_previous_and_current_subscriptions`, `failed_binding_replacement_keeps_the_previous_subscription` | pass | New subscription succeeds before the previous is unsubscribed |
| The harness candidate gate names and finds the real ACP target/fixture; focused tests and quick pass | `dev/harness_lab/improve.py`, `dev/harness_lab/tests/test_improve.py`; §4 | pass | `cli_protocols` / `acp_stdio.inc` |

## 3. Production implementation evidence

- `src/acp.rs`: adds connection-local session bindings and the binding/limit error helpers; `session/prompt`, `session/cancel` and `session/close` require a bound id; `session/load`/`session/resume` check the cap for new ids and allow rebinding an existing id; `update_session_binding` subscribes the replacement before unsubscribing the previous projection; `session/close` and shutdown unsubscribe remaining bindings.
- `dev/harness_lab/improve.py` and its test: the candidate gate and fixture expectation now name `cargo test -p codegg-cli --test cli_protocols -- acp` and `crates/codegg-cli/tests/cli_protocols/acp_stdio.inc`.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg --lib -- acp
cargo test -p codegg-cli --test cli_protocols acp
python3 -m unittest dev.harness_lab.tests.test_improve
scripts/verify.sh quick
```

### Results

- ACP unit tests: 36 passed.
- CLI ACP protocol test: 1 passed.
- Harness-lab unittest: 48 passed, 2 skipped.
- `scripts/verify.sh quick`: 151 guards passed, 0 failed.

## 5. Invariant review

- Session bindings are connection-local; a session created on another connection is not usable from this one.
- No turn is submitted for an unbound prompt or cancel.
- `MAX_ACP_SESSIONS` is unchanged and applies to new bindings; rebinding an existing id at the cap is allowed.
- A replacement subscription succeeds before the previous subscription is removed; a failed replacement leaves the prior subscription bound.
- Close and shutdown clean up every remaining binding.

## 6. Failure and recovery review

- A failed subscription replacement leaves the previous binding intact.
- A refused load/resume at the cap does not allocate a binding.
- Cross-connection prompt and cancel requests return `-32602` without side effects; unknown notifications keep their existing no-response behavior.
- Close/cancel cleanup paths retain the existing pending-permission denial and cancellation sequence.

## 7. Migration and compatibility review

No storage layout, migration, protocol DTO or capability variant changed. Existing ACP clients continue to use the same methods; a client must now use the connection that holds the binding, and `session/load`/`session/resume` remain the way to bind an existing session.

## 8. Security review

The change narrows authority: an unbound or cross-connection id cannot prompt, cancel or close a session. The per-connection cap is enforced before allocation, and failed replacements do not drop a live subscription. No secrets or logging changes.

## 9. Documentation and operations

Updated `architecture/acp.md` with the connection-bound session contract, cap and unsubscribe ordering, and a dated source verification. The matching server skill describes the HTTP/WebSocket server and made no ACP session-binding statement, so it was not changed. The harness gate and fixture expectation were corrected in `dev/harness_lab/improve.py` and its test.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | Live ACP `load`/`resume`/`close`/`cancel`/`authenticate` were not exercised against an external ACP client. | Focused unit and CLI protocol tests cover the binding, cap and subscribe ordering; live adapter behavior remains environment-dependent. | None required by R003; keep live ACP as a recorded environment limitation. |

## 11. Roadmap disposition

Milestone R003 closed. R001, R002 and R004–R007 are independent and closed in the same local Workorder 9 Goal 2 pass.

## 12. Registry updates

Updated the roadmap status table and `plans/registry.md` row to closed with this record; Workorder 9 progress recorded locally. No push was performed.

## Source verification

**2026-12-22** — re-read the ACP session dispatch arms, `MAX_ACP_SESSIONS` and `update_session_binding` in `src/acp.rs`, the `cli_protocols` ACP fixture, and the harness gate; ran the commands above and `scripts/verify.sh quick` on the worktree at baseline `f0e063c8a` with the Goal 2 changes uncommitted.
