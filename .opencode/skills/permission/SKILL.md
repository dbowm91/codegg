---
name: permission
description: Permission levels, rules, approval modes, sandbox containment, and the bounded automatic reviewer in codegg
version: 1.0.0
tags:
  - permission
  - approval
  - sandbox
  - security
---

# Permission Module Guide

Operational guide for changing `src/permission/` and the approval/sandbox
surfaces around it. The full contracts live in `architecture/permission.md`,
`architecture/approval_reviewer.md`, and `architecture/security.md`; this
skill covers the ordering and isolation invariants that are easy to break.

## Layout

| Path | Purpose |
|------|---------|
| `src/permission/mod.rs` | `PermissionLevel`, `PermissionRuleset`, `ToolRule`, `PermissionChecker`, `PermissionStore`, `DoomLoopDetector` |
| `src/permission/modes.rs` | `ModeDefinition` + `BuiltinModes` (`review`, `debug`, `docs`) and `mode_ruleset` |
| `src/permission/reviewer.rs` | Bounded automatic reviewer used by `ApprovalMode::Automatic` |
| `src/permission/approval.rs` | Approval plumbing shared with the router |
| `crates/codegg-core/src/approval.rs` | `ApprovalMode` (`Interactive` default, `Automatic`, `Yolo`) |
| `crates/codegg-core/src/work_order/model.rs` | `SandboxRequest` (`ReadOnly`, `WorkspaceWrite`, `FullHost`) |
| `crates/codegg-core/src/bus/mod.rs` | `PermissionRegistry`, `QuestionRegistry` |

## A process denial is NOT a permission denial

M005 corrective C005 added a refusal that lives next to the permission system
without being part of it. A process surface on a checkout reserved by a live
agent-run group is refused with a typed `ToolError::ProcessDenied`, and the
refusal is **not** a `ToolError::Permission`.

A permission failure is a judgement about *this caller*: it may not do this,
and a different caller may. A process denial is a fact about *this checkout*:
it is shared, and a shared checkout admits no unqualified process. The
caller's own authorization decision stands and is still recorded; the
refusal is a profile fact layered on top of it.

So: never turn a process denial into a permission prompt, and never let a
model argument widen the profile. The scope is the daemon-resolved checkout
root of the execution, never a model-supplied working directory.

M005 corrective C006 adds the profile's **placement**, and it follows the
same rule: the shared checkout is entered by an explicit, durable,
defaulted `RunPlacement`, never by a permission grant and never by inference
from a group. A child placed on a shared checkout is *narrowed* before it
runs — every tool that can reach a process in the checkout is denied in its
effective profile — so the denial and the placement agree rather than
contradicting each other. The permission, sandbox and Git-authorization
layers still apply on top and can only narrow further.

## Key Invariants

- **The registries are synchronous.** `PermissionRegistry::register`
  (`crates/codegg-core/src/bus/mod.rs`), `respond`, and
  `QuestionRegistry::register` / `answer_question` are plain `fn`, handing out
  `oneshot::Sender`s.
- **Register before publishing.** Register the responder FIRST, then publish
  the `Pending` event. Publishing first leaves a window where the human answers
  before anyone is listening and the answer is dropped.
- **Prefer the scoped variants.** `respond_scoped` and
  `answer_question_scoped` key on `(session_id, id)`. Use them
  whenever a session identity is available so a stale answer cannot land in a
  different session.
- **Approval and sandbox are orthogonal axes.** `ApprovalMode` controls who
  answers an escalation; `SandboxRequest` controls what containment the
  process runs under. Never derive one from the other.
- **Ceilings still apply in `Yolo`.** `yolo` auto-allows escalations *within
  the authority ceiling*; an explicit deterministic `Deny` still denies.
- **Delegated children inherit parent mode, never broader, and fail closed
  without a human channel.** `SubAgentRequest.parent_approval_mode` and durable
  `JobPayload::{Subagent,SubagentRun}.parent_approval_mode` carry the parent
  mode; `resolve_child_approval_mode` clamps via `child_mode_allowed` and
  legacy payloads default to `Interactive`. Child loops call
  `set_human_approval_channel(false)`: any human wait returns a typed denial,
  never an unanswerable `PermissionPending`; `resolve_child_sandbox` still
  narrows.
- **Native file mutations use authenticated roots.** `write`, `edit`,
  `apply_patch`, and `replace` may write inside the resolved workspace or the
  session's private/shared scratch grants without the general permission
  default, including `permission.default = "ask"`. Explicit tool/path `Ask`
  and `Deny` rules still win. Keep scratch authority session scoped and host
  validated; shell and Git do not inherit it.
- **Carry the accepted decision through execution.** Agent tool calls pass an
  immutable `ExecutionAuthorizationContext` (snapshot, receipt, bounded
  command-preflight result) through the broker and retries. Bash must consume
  that preflight result once and refuse a profile mismatch or unavailable
  required filesystem enforcement before dispatch.
- **Keep audit claims tied to obtained facts.** Command events may carry the
  accepted receipt/source/revision, requested profile, bounded route/risk
  labels, and the actual filesystem/network outcome. Landlock-only network is
  `unrestricted`; a timeout without a returned result is not an enforcement
  claim. Record digests and bounded labels only, never command text or output.
- **Sandbox backend names do not imply parity.** Linux Landlock is a filesystem
  allowlist with `no_new_privs`; macOS Seatbelt confines writes but allows broad
  reads, network access, inherited descriptors, and Apple Events / Launch
  Services channels. Keep backend limits visible in `architecture/security.md`.
- The opt-in Linux Bubblewrap protected-mount candidate refuses a deny path
  beneath a writable grant. A mask attached to a file or directory in a
  host-backed writable mount can be detached by renaming that entry after
  setup; do not claim that nested deny is stable there.
- Trusted `egggit` preflight refuses a repository that already has an object
  alternate in its Git directory or linked-worktree common directory. Trusted
  object-reading commands use a private command-scoped copy of regular loose
  and packed objects with no `objects/info`; later alternates and source-object
  writes cannot change that view. This applies only to the explicit trusted
  read allowlist. Object-writing mutations such as commit/tag creation remain
  on the separate C002 contained-Git path. Snapshot cost is proportional to
  the object store; a local 105 MiB fragmented repository took 2.95 seconds
  for setup plus `git status`, so no production Git route is enabled.
- **`Automatic` is never silent Yolo.** With no reviewer model configured,
  `Automatic` defers to the human.
- **Scratch recovery is advisory.** A structured write to a known host temp
  root may suggest the current private scratch path after path authorization
  rejects it. Never rewrite the request, expose an ungranted shared path, or
  let a suggestion override explicit Ask/Deny. Structured reads and shell
  commands keep their normal semantics.
- **The model answers before the human for a temp-root write.** An implicit
  `Ask` on a structured `write` of a known host temp root outside every
  authorized root is refused to the model; a repeat reaches the human. Only the
  implicit default is replaced: tool rules, path rules, stored decisions and hard
  denies still ask. Scoped to `write`. The approval dialog names why when it
  cannot recover arguments. See `architecture/permission.md`.

## The Automatic Reviewer

`ApprovalMode::Automatic` routes through `resolve_automatic_escalation`
(`src/permission/reviewer.rs`) from two entry paths: the `Automatic` arm of the
mode match, and `resolve_general_ask_via_human`'s `Automatic` arm
(`src/agent/tool_batch.rs`). It accepts only an escalation — never an
`Allow`/`Deny` input — and returns its own bounded allow/deny or falls back to
the human.

`ReviewerConfig` (`src/permission/reviewer.rs`) bounds clamp rather than trust
the caller: `with_model`, `with_max_investigation_calls`, `with_deadline_ms`
(1_000–120_000 ms), `with_max_output_chars` (512–16_384), `with_headless_deny`,
and `with_max_equivalent_denials` (1–10). A blank/over-long/NUL-bearing
`with_model` disables `preferred_model`. The reviewer never re-decides a hard
`Deny`, and `is_reviewer_tool_allowed` restricts it to `REVIEWER_ALLOWED_TOOLS`.

## Guards

Run after touching approval, reviewer, or sandbox behavior:

```bash
python3 scripts/check_approval_reviewer.py
python3 scripts/check_approval_router.py
python3 scripts/check_sandbox_contract.py
python3 scripts/check_sandbox_policy_wiring.py
```

All four run in `scripts/verify.sh quick` and CI: `check_sandbox_contract.py`
and `check_sandbox_policy_wiring.py` in the plain tier, and
`check_approval_reviewer.py` / `check_approval_router.py` with self-tests.

## Testing

```bash
cargo test -p codegg permission::
cargo test --test security_permission -- approval_reviewer     # reviewer isolation contract
cargo test --test security_permission -- sandbox_landlock
cargo test --test security_permission -- sandbox_policy_wiring
cargo test -p codegg-core approval
```

Integration tests are **families** under `tests/<family>/`: `cargo test --test
<member>` selects zero tests and exits 0. Use `cargo test --test
security_permission -- <member>`. New `#[tokio::test]`s default to
`current_thread`; use `worker_threads = 2` only for real concurrency.

## See Also

- `architecture/permission.md` — authoritative permission contract
- `architecture/approval_reviewer.md` — reviewer contract
- `architecture/security.md` — sandbox profiles, containment, command
  classification, and the security-scanning signals the tiering consumes
- `architecture/audit.md` — execution metadata and audit evidence boundaries
- `.opencode/skills/bus-projection/SKILL.md`

## Source verification

Checked 2026-12-18: all four guards' `scripts/verify.sh`/CI wiring; `tests/security_permission/approval_reviewer.inc`; `ApprovalMode` `{Interactive, Automatic, Yolo}`; M012 symbols `src/agent/worker.rs::resolve_child_approval_mode`, `src/agent/tool_batch.rs::deny_without_human_approval_channel`, `crates/codegg-core/src/approval.rs::child_mode_allowed`, `crates/codegg-core/src/jobs/mod.rs::JobPayload`, `src/tool/task.rs::parent_approval_mode_from_context`.
