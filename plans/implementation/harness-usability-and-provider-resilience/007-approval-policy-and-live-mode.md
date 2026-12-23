# Harness Usability and Provider Resilience Milestone 007 — Approval policy and live mode

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/007-status.md`

Repository baseline: `work/workorder2-20261215` at `7d6ecfe39`

Source roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#27-security-requirements`
- `plans/000-long-term-specification.md#29-system-invariants`

Applicable ADRs:

- `plans/adrs/ADR-0097-sandbox-scoped-approval-policy-and-live-mode-changes.md`

Primary class: capability

## 1. Objective

Reduce approval prompts to real risk by auto-allowing read-only and sandbox-abiding writes, fix
permission classification and preflight-escalation drift, audit interactive mode, and make
`/approval` mode changes take effect immediately during an active turn.

## 2. Why this milestone is ready

`PermissionChecker`, `ApprovalRouter`, `tool_batch` policy handling,
`RuntimePreferenceStore`/`RuntimePolicySet` and sandbox profiles exist with focused tests and
guards. ADR-0097 fixes the policy; no storage schema rewrite is needed beyond existing revisioned
preferences.

## 3. Current implementation evidence

- `src/permission/mod.rs` `tool_category_for_name()` omits `math_eval` even though
  `EggsactTool` registers `math_eval` as `ToolCategory::ReadOnly` in
  `src/tool/deterministic.rs`; `todoread`/`present` classification drifts from
  `architecture/permission.md`. `PermissionChecker::check()` short-circuits permission-free
  categories unless stored Deny exists.
- ReadOnly still undergoes security/sensitive-path escalation in `src/agent/tool_batch.rs`;
  structured write/edit/apply_patch/replace use a separate path-validation surface. Sandbox mapping
  in `crates/codegg-sandbox/src/lib.rs` feeds `BashTool`; the comment on
  `AgentLoop::set_sandbox_profile` is stale.
- Preflight contract mismatch: `architecture/permission.md` says an advisory cannot create an
  escalation or override stored decisions, but `preflight_requires_escalation()` returns true for
  any nonempty summary and escalates inside the Allow/Ask arm.
- `/approval` TUI dispatch (`commands/policy.rs`) sends `CoreRequest::RuntimePolicySet` with
  expected revision to `RuntimePreferenceStore`. Daemon loads mode/sandbox/network at turn
  admission (`src/core/daemon_turns.rs`); the loop captures an immutable policy snapshot at
  turn/batch boundary (`src/agent/loop.rs`), so mid-turn changes persist but do not affect the
  active turn; there is no TUI-to-live-loop setter.
- Approval dialogs queue in `app/mod.rs`; responses go through `PermissionRespond`. Automatic
  mode reviewer lives in `tool_batch.rs`/`approval_reviewer.md`.
- Guards: `check_policy_surface.py`, `check_approval_router.py`,
  `check_approval_reviewer.py`, `check_sandbox_policy_wiring.py`,
  `check_authorization_matrix.py`.

## 4. Invariants that must not regress

- Stored Deny decisions, hard security denials, sensitive-path escalations and sandbox containment
  always win; sandbox enforcement itself is not weakened.
- Approval changes are authorized, revision-checked and persisted; completed decisions are not
  retroactively altered.
- The approval router remains the only path for gating decisions; the approval reviewer keeps its
  bounded role.
- Interactive mode's queued-dialog/one-visible-dialog and answer semantics remain intact.

## 5. Scope

### In scope

- Authoritative tool category mapping from tool declarations (fixing math_eval/todoread/present
  drift).
- Sandbox-scoped auto-allow for read-only and sandbox-abiding workspace writes/edits; approvals
  focused on out-of-sandbox, destructive/host mutation, sensitive paths and stored denials.
- Preflight advisory contract fix: escalation only on typed finding.
- Live mid-turn `/approval` propagation and pending-approval re-evaluation; interactive-mode
  audit and fixes.
- Documentation and guard updates.

### Explicitly out of scope

- Changing sandbox backend implementations or adding new sandbox profiles.
- Removing the automatic approval reviewer or YOLO hard boundaries.
- Reworking unrelated authorization policies.

## 6. Required production changes

### Core/domain and permission policy

- Make tool-declared `ToolCategory` the single source for permission-free classification; derive
  or verify `tool_category_for_name` against registrations so no tool drifts (math_eval,
  todoread, present and any others). Add a consistency test/guard.
- Implement sandbox-scoped policy resolution: read-only tools and workspace-scoped writes/edits/
  patch operations inside the effective sandbox profile and allowed roots auto-allow without a
  prompt in normal interactive/ask mode; outside-sandbox reads/writes (including FullHost
  requirement), destructive/host-mutating shell operations, sensitive paths and policy-required
  categories escalate to approval; stored Deny and hard denials always win. Shell commands that
  preflight classifies as staying inside the sandbox and non-destructive may proceed; any typed
  escalation finding prompts. Automatic mode keeps its reviewer semantics for the remaining
  escalations; YOLO keeps hard refusals.
- Fix `preflight_requires_escalation()` to require an explicit escalation finding; an advisory
  result without findings never escalates or overrides stored Allow/Deny. Correct tests that
  encoded the old mismatch.

### Runtime and concurrency

- Add a daemon-owned live policy snapshot with revision (mode/sandbox/network) shared with active
  loops. At each permission decision, the active loop reads the current revision so a
  `RuntimePolicySet` change applies immediately to that turn; persist through the existing
  preference store with compare-and-set. Pending approval dialogs are re-evaluated under the new
  mode (e.g., switching to YOLO/automatic resolves eligible pending requests per new policy;
  switching to interactive gates subsequent calls). No retroactive change to completed calls; no
  cross-session policy leakage. Ensure stale revisions cannot overwrite newer policy.

### Frontend or operator surface

- Audit and fix interactive mode end to end: queueing when multiple approvals arrive, one visible
  dialog, response routing (WS and local transports), denial behavior, dialog clearing order, and
  display of the current mode. `/approval` mid-turn updates the visible mode and takes effect
  without a new turn; the user can observe prompt-skipping for read/write sandbox operations and
  prompts for out-of-sandbox operations.

### Documentation and static guards

- Update `architecture/permission.md` (sandbox-scoped auto-allow, preflight finding contract, live
  policy revision and pending-approval semantics) and `docs/security-semantics.md` or
  `docs/tui.md` as appropriate; update or add policy/approval/sandbox guards' expectations only
  where the contract intentionally changes (never weaken).

## 7. Ordered work packages

### Work package A — Category authority and preflight finding contract

Intent: permission-free tools (including math_eval) never prompt from mapping drift; advisory
results never escalate.

Acceptance evidence: category consistency tests, math_eval/etc tests, preflight finding-gating
tests.

### Work package B — Sandbox-scoped auto-allow

Intent: read-only and sandbox-abiding writes proceed; outside/destructive/stored-deny still gate.

Acceptance evidence: unit/integration tests across read/write/shell/sensitive paths and sandbox
profiles including stored Deny precedence.

### Work package C — Live mid-turn /approval and interactive audit

Intent: mode changes apply immediately during a turn and pending approvals behave correctly.

Acceptance evidence: loop/policy tests for live revision and pending re-evaluation; interactive
mode audit tests; live tui-test receipt changing /approval mid-turn.

## 8. Failure, cancellation, restart, and contention semantics

Policy reads are atomic/revision-checked; concurrent `/approval` writes use compare-and-set and a
stale write returns conflict without changing policy. If the daemon restarts, policy loads persisted
preferences at turn admission and the live snapshot is rebuilt. Pending approvals on disconnect or
denial resolve as refusal/cleanup without stranding the daemon. Tool calls already completed are not
re-evaluated. Cancellation/turn stop clears pending requests safely.

## 9. Compatibility and migration

Existing stored grants/denials, policy preferences and sandbox settings remain valid. Request DTOs
stay backward-compatible; additive live-policy revision/internal handle changes are daemon-internal.
No destructive storage migration. Default behavior changes deliberately (fewer prompts); docs explain
it.

## 10. Required tests

### Focused unit tests

- Category mapping matches every registered tool declaration; permission-free tools (math_eval,
  todoread, present, etc.) do not prompt; stored Deny still denies.
- Preflight escalation true only for typed findings; advisory-only does not escalate or drop stored
  Allow.
- Sandbox-scoped policy: read-only inside/outside, workspace write inside/outside, destructive shell,
  sensitive path, sandbox profiles, FullHost.
- Live policy revision changes permission decisions mid-turn; pending approval re-evaluation.

### Integration tests

- Permission/approval router interactive flows: multiple queued approvals, one visible dialog,
  answer/deny, WS/local routing.
- `/approval` persistence via RuntimePolicySet and revision conflict.

### Restart and recovery tests

- Policy reload after daemon restart; pending approval cleanup on restart.

### Contention and cancellation tests

- Concurrent /approval updates and stale revision; turn cancellation while approval pending.

### Security and negative tests

- Stored Deny/hard denial never bypassed by mode/sandbox auto-allow; YOLO respects hard refusals;
  outside sandbox prompt preserved; sensitive path escalation preserved; no policy update authorized
  without existing approval authority.

### Migration and compatibility tests

- Existing preference rows load under the live snapshot; old client requests still work.

## 11. Required verification commands

```bash
cargo test -p codegg --lib -- permission
cargo test -p codegg --lib -- tool_batch
cargo test -p codegg --lib -- approval
cargo test -p codegg --lib -- policy
cargo test -p codegg-tui --lib -- approval
python3 scripts/check_policy_surface.py
python3 scripts/check_approval_router.py
python3 scripts/check_approval_reviewer.py
python3 scripts/check_sandbox_policy_wiring.py
python3 scripts/check_authorization_matrix.py
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/permission.md` — sandbox-scoped policy, preflight contract, live policy revision.
- `architecture/approval_reviewer.md` if reviewer interaction changes.
- `docs/tui.md` — /approval mid-turn and interactive approval behavior.
- `docs/security-semantics.md` if user-facing semantics described there.

## 13. Acceptance criteria

- Normal non-YOLO sessions prompt only for out-of-sandbox, destructive/host-mutating,
  sensitive-path or policy-required operations; read-only tools including @math_eval@ and
  sandbox-abiding workspace writes do not prompt.
- Stored denials/rules and sandbox boundaries remain enforced; preflight advisory alone never
  escalates.
- `/approval` changes (interactive/automatic/yolo) persist and take effect immediately during an
  active turn, verified by asking an agent to test the harness and changing /approval mid-turn.
- Interactive approval mode works as intended for queued/multiple approvals.

## 14. Stop conditions

- If live mid-turn policy propagation requires weakening stored Deny or sandbox enforcement, stop
  and report.
- If an approval guard encodes a conflicting accepted contract that cannot be updated through the
  sanctioned decision process, stop and report.

## 15. Closure evidence required

Permission/policy/approval test output, guard results, updated architecture/docs, and a live
`tui-test` receipt showing mid-turn /approval change affecting an active agent turn.

## 16. Handoff notes

Never weaken guards to pass; update authoritative contracts and tests deliberately. Use isolated
HOME/daemon state for live approvals. The default shell cwd is another worktree; use absolute
candidate paths.
