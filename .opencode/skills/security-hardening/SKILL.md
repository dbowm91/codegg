---
name: security-hardening
description: Review CodeGG changes against explicit trust boundaries and bounded inputs
version: 1.0.0
tags: [security, sandbox, authorization]
---

# Security hardening

Treat workspace content, plugin data, provider responses, and skill metadata
as untrusted input. Keep authority in the existing permission, sandbox,
authorization, and execution owners. Validate paths at the point of use,
bound input and output sizes, and avoid including credentials or sensitive
file bodies in diagnostics.

For process or command changes, consult `architecture/security.md`,
`architecture/permission.md`, and `architecture/approval_reviewer.md`, then run
the relevant sandbox and execution-ownership guards from `AGENTS.md`. A new
authority boundary or public security contract needs the repository's planning
and ADR process; a documentation guide does not establish permission.

Prefer deterministic fixtures for traversal, symlink, malformed input,
oversized payload, stale state, cancellation, and unauthorized action cases.
Record which cases ran and what remains unverified. Do not present a static
guard or compilation as proof of end-to-end security behavior.

On Windows, Job Object process-tree ownership is not filesystem or network
containment. Keep constrained requests fail-closed until native token/ACL
behavior and any private enforcement-status handoff have observed Windows
evidence; the platform guarantee matrix lives in `architecture/security.md`.
Drive/UNC/ADS/reparse checks on policy path strings are pre-launch diagnostics;
they do not establish handle identity, detect hardlink aliases, or prevent a
path replacement after validation. Keep those cases as native enforcement
gates for M004/M006.

The C010 AppContainer ACL fixture is only for fresh runner-owned disposable
roots. It journals the original and expected DACLs before mutation, verifies
the directory volume/file identity on recovery, restores only an exact
descriptor match, and preserves drift as a conflict. Its temporary test journal
is not the production daemon-owned storage path. Do not treat its allowed/denied
traces as production backend or existing-workspace authority evidence.

Remote SSH host trust is pin-only: only `codegg remote trust` may use
`StrictHostKeyChecking=accept-new`, daemon channels keep strict checking, and
a changed host key has no override. A stored SSH password lives only in
`<data-dir>/remote/credentials.json` encrypted with the master key; the
one-shot askpass handoff file is 0600 under `<data-dir>/remote/askpass/` and
is unlinked on every path. A password never reaches argv, host rows, audit
metadata, events or logs, and an unknown host key or transport failure never
launches askpass. `scripts/check_remote_trust_policy.py` enforces the
policy; treat it as a static check, not proof of live-host behaviour.

Remote execution keeps the coordinator as the sole authority: the node holds no
approval decision, audit authorship, session, store or scheduler authority, and
every forwarded tool call still crosses `ToolBroker` with the same permission,
approval and contract checks as a local call. A tool with no remote class fails
assertion, not silently runs locally: every `Tool::remote_class` declaration is
checked by `scripts/check_remote_tool_classification.py --self-test`, per-target
and must-refuse tools become `RemoteRefusalTool` refusals rather than proxies,
and a lost node invocation is a typed error, never a second execution or local
fallback. Remote directory browse/create requests require an active connected
host, validate a single name component on the coordinator before the node RPC,
return typed codes without raw remote stderr, and audit create attempts with
`remote.host_id` metadata. Remote node auto-start clears the environment and
passes only `HOME` and a non-empty `PATH` (the proxy's path or a standard
system path), so sandbox target resolution works without inheriting arbitrary
SSH session variables. Treat these as bounded static and deterministic checks,
not live-host evidence.

## See Also

- `architecture/security.md` — authoritative sandbox and containment contract,
  including the platform guarantee matrix
- `architecture/permission.md` — approval modes, escalation, and the boundaries
  a security change must not widen
- `architecture/approval_reviewer.md` — the bounded automatic reviewer
- `architecture/authorization.md` — per-operation capability matrix
- `architecture/audit.md` — the durable structural audit trail
- `.opencode/skills/permission/SKILL.md` — the approval/sandbox ordering rules
- `.opencode/skills/tool-execution/SKILL.md` — process and writer-permit surfaces

## Source verification

Verified 2026-12-20 for R005 remote execution authority against `src/tool/remote.rs::{RemoteToolClass,RemoteRefusalTool,RemoteProxyTool}`, `src/tool/mod.rs::ToolRegistry::into_remote_registry`, `src/core/daemon_repos.rs::{remote_directory_list,remote_directory_create,validate_directory_name}`, and `scripts/check_remote_tool_classification.py`; earlier 2026-12-19 check covered `src/remote/launcher.rs::spawn_node_proxy`, `src/remote/askpass.rs::run_askpass_from_path`, `src/remote/credentials.rs::RemoteCredentialStore`, and `scripts/check_remote_trust_policy.py` — re-verify the symbols this skill names before relying on a line number. Also checked 2026-12-20 the auto-started node environment (`src/node/unix.rs::{node_process_environment,node_autostart_command}`): the proxy clears the environment and passes only `HOME` and a non-empty `PATH`.
