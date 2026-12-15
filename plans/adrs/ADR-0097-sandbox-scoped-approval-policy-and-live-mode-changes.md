# ADR-0097: Sandbox-scoped approval policy and live approval-mode changes

Status: accepted — owner acceptance recorded 2026-12-15

Date: 2026-12-15
Accepted: 2026-12-15

Decision owners: repository owner (David Bowman)

Related specification sections:

- `plans/000-long-term-specification.md#27-security-requirements`
- `plans/000-long-term-specification.md#29-system-invariants`

Affected subsystem roadmaps:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md` — M007.

## Context

Normal sessions prompt too often: `PermissionChecker::check()` may short-circuit permission-free
categories, but `tool_category_for_name()` omits `math_eval` although the tool declares
`ToolCategory::ReadOnly`; ReadOnly still hits security/sensitive-path escalation; structured
writes inside the sandbox are governed separately; the preflight advisor escalates any nonempty
summary rather than a finding, contrary to `architecture/permission.md`; and the loop captures an
immutable policy snapshot at turn admission so `/approval` changes during a turn apply only to the
next turn. The owner wants read-only and sandbox-abiding writes auto-allowed, approvals centred on
out-of-sandbox/destructive actions, and /approval changes effective immediately even mid-turn, while
preserving stored denials and sandbox enforcement.

## Decision drivers

- Tool-declared category is the single permission-free classification authority.
- Sandbox-abiding reads and workspace writes proceed without prompting; outside-sandbox,
  destructive, sensitive-path and stored-deny decisions still gate.
- Preflight escalation requires a typed finding, not merely that the advisor ran.
- /approval mode changes apply at the next permission decision in the active turn, safely and
  without bypassing the approval router.

## Considered options

### Option A — Sandbox-scoped default policy plus live revision-checked policy (chosen)

Unify classification on `ToolCategory`; auto-allow ReadOnly and workspace-scoped,
sandbox-abiding writes/edits; escalate actions outside the effective sandbox, destructive/host
mutations, sensitive paths, stored Deny/hard security refusals, and categories policy requires.
Gate preflight escalation on explicit findings. Publish a daemon-owned policy snapshot with revision
and have the active loop read the current revision at each permission decision so /approval updates
apply immediately and persist.

### Option B — Keep turn-frozen policy snapshot

Rejected: mid-turn /approval changes would not take effect until the next turn.

### Option C — Only suppress read-only prompts, keep write prompts

Rejected: work order requires sandbox-abiding writes not to require approval.

### Option D — Auto-approve all non-destructive tools regardless of sandbox

Rejected: outside-sandbox operations are exactly where approval remains valuable.

## Decision

The default interactive/ask policy auto-allows permission-free categories and read-only tools inside
the allowed roots, and workspace writes/edits/patch operations that stay within the effective
sandbox, subject to: stored Deny/hard security denials always win; outside-sandbox reads/writes,
host-mutating shell commands, destructive commands, sensitive paths and policy-required tool
classes still require approval; the approval reviewer's role is unchanged. Tool category mapping is
derived from tool declarations (including `math_eval`, `todoread` and `present`). Command
preflight escalation occurs only when preflight returns an explicit escalation finding; an advisory
that merely ran never escalates or overrides stored decisions. `/approval` changes are persisted
through `RuntimePolicySet` and applied live: the daemon exposes the current revision, the active
loop re-reads it at each permission decision (and re-evaluates any pending approval under the new
mode where safe), so switching interactive/automatic/yolo mid-turn is effective immediately without
weakening sandbox boundaries or retroactively changing completed decisions.

## Consequences

### Positive

- Far fewer prompts for normal read/write work; approvals focus on real risk.
- Mid-turn /approval behaves as users expect.

### Negative

- Live policy reads add a small per-decision check and require revision consistency tests.
- Changing the frozen-snapshot assumption touches loop concurrency and needs careful docs.

### Neutral or deferred

- Fine-grained per-tool allowlists beyond the sandbox policy are out of scope.

## Compatibility and migration

Existing stored permission grants/denials, sandbox profiles and approval reviewer behavior remain
valid. Additive policy revision/state is internal; /approval request shapes stay
backward-compatible. Existing tests that expected read-only prompts or unconditional preflight
escalation are corrected to the contract rather than waived.

## Security and reliability implications

Sandbox enforcement, sensitive-path/security escalations, stored Deny and hard refusals are
preserved. Live mode changes are authorized, persisted and revision-checked; a stale revision
cannot flip policy silently. Pending approvals are re-evaluated without granting authority the new
mode does not have, and YOLO still respects hard sandbox/security refusals.

## Verification

Unit tests for category mapping, inside/outside sandbox read and write, stored Deny precedence,
preflight finding gating, live policy revision at permission decision and pending approval
re-evaluation; interactive-mode audit; live `tui-test` mid-turn /approval change during an agent
turn; architecture/permission.md updated; policy/approval/sandbox guards and self-tests.

## Acceptance record

Accepted by the repository owner (David Bowman) on 2026-12-15 under work order 2, following the owner's direction that read-only and sandbox-abiding write events not require tool approvals and that /approval changes apply immediately during a turn. Acceptance authorizes M007 only; stored denials and sandbox enforcement remain unweakened.

## Supersession

None.

## Source verification

Verified 2026-12-15 against `src/permission/mod.rs`, `src/agent/tool_batch.rs`,
`src/tool/deterministic.rs`, `src/agent/loop.rs`, `crates/codegg-core/src/approval.rs`,
`crates/codegg-sandbox/src/lib.rs`, `src/core/daemon_turns.rs` and
`architecture/permission.md` at `7d6ecfe39`.
