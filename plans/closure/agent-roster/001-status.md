# Agent Roster M001 — Closure Status

Status: closed — implementation complete and the canonical gate green, with two parent corrections recorded in §7

Source implementation plan: plans/implementation/agent-roster/001-roster-axes-and-enforcement.md
Accepted decision: plans/adrs/ADR-0068-agent-roster-axes-are-declared-and-enforced.md (accepted, 2026-11-28)
Repository baseline / branch: 77f32ebed072dcbd58ae9981c7983eb50494a538 / feat/auto-20261126-cae46b00

## 1. Finding and scope

The M001 roster-axis implementation is present: selectable, subagent, and default are resolved independently of hidden; selection, session defaulting, spawn refusal/schema, prompt disclosure, generated built-ins, and the ADR consistency guard use the declared axes. No new agent was added. The roster work does not change tool permission policy.

The milestone is closed. The two obstacles recorded when the implementation landed
were both resolved on 2026-11-28: the comment-budget drift in `src/agent/loop.rs`
and the three `/advisor` command-catalog count pins belonged to the
advisor-consultation workstream, which corrected them; and this milestone's own
diff carried two composition defects that the parent found and fixed once the gate
could reach them (§7). Nothing in the target axes, the builtin table, or any
permission rule changed as a result.

## 2. Build grant audit

Baseline assumption: no operator/global [permission] overrides, no session permission overrides, no saved permission decisions, and no active mode changes. This records the baseline only; user/session decisions can change the result. No permission rule or global default was changed.

assets/agents/build.toml:10-16 declares only task = "allow". active_agent_rules selects the build agent's rules (src/agent/agent_loop_factory.rs:67-72); the runtime checker resolves agent rules before session and config rules (src/permission/mod.rs:1851-1909). Agent permission rules default to Ask (src/agent/definition.rs:141-218), and the global fallback is Ask (src/permission/mod.rs:2541-2545). Under this baseline, the built-in config Ask for task is overridden by build's explicit grant. Explicitly configured restrictions are clamped by the safety envelope; commit, todowrite, and todoread are also stamped into the resolved agent as hard-deny entries (src/agent/definition.rs:302-340, 626-632).

| Tool / form | Effective baseline result |
|---|---|
| task | Allow — the sole build-declared rule. This grants dispatch only; the spawned agent's tools are separately permission-checked. |
| Read-only tools: read, glob, grep, list, webfetch, websearch, codesearch, lsp, diff, security, skill, tool_search, plan_enter, plan_exit, repo_search, repo_fetch, repo_map, research, research_search, batch_fetch, security_search, evidence_bundle, mcp_resource_search, mcp_resource_read, memory_search, memory_get, context_read, extension_search, present | Allow by permission-free category, except an explicit saved Deny. |
| Safe in-app tools: todowrite, todoread, question, invalid, extension_install_request | Allow by permission-free category, except an explicit saved Deny. Although the safety envelope stamps todowrite and todoread as deny in the agent map, PermissionChecker::check short-circuits these categories before configured/agent rules and only checks for a saved Deny (src/permission/mod.rs:1171-1186). Do not report the stamps as effective checker denials under this baseline. |
| commit tool | Deny by the hard-deny rule; it is not equivalent to the git tool's commit subcommand. |
| write, edit, apply_patch, replace | Ask under the ordinary rules, including outside authenticated writable roots. A validated session workspace/private-scratch target can be relaxed from only the default Ask by check_trusted_root_mutation; explicit rules, saved decisions, and denials remain authoritative (src/permission/mod.rs:1273-1330). This is path-conditional, not a blanket Allow. |
| image, lsp_preview_apply, and other mutating tools without an explicit build grant | Ask from the config/default Ask. The named default Ask set is edit, apply_patch, replace, write, task, image; task is the sole one overridden by build (src/permission/mod.rs:2461-2475). Unknown mutation-category tools also fall back to Ask. |
| git | Read-only subcommands are Allow; mutating subcommands are Ask. The typed Git tool checks argv-specific forms, so e.g. git remote -v and git remote add do not share one grant. |
| Shell-execution tools: bash, terminal, test, python_script, job, ci_watch | Command-sensitive: non-destructive commands with arguments are Allow; destructive or configured advisory patterns are Ask; absent an applicable command decision, fallback is Ask. No blanket shell Allow was added. |

Ask findings: build's structured file mutation outside the validated roots, image, unlisted mutation tools, Git write forms, and destructive/advisory shell commands can resolve to Ask because no build rule authorizes them. The trusted-root exception is limited to validated workspace/private-scratch paths. These findings are recorded without widening build rules or global defaults.

## 3. Built-in migration and selection evidence

| Built-in | Old mode | Old hidden | selectable | subagent | default |
|---|---|---:|---:|---:|---:|
| build | Primary | false | false | false | true |
| compaction | Subagent | true | false | false | false |
| explore | All | false | false | true | false |
| general | Subagent | false | true | true | false |
| plan | Primary | false | true | false | false |
| research | All | false | true | true | false |
| security-review | Subagent | false | true | true | false |
| summary | Subagent | true | false | false | false |
| title | Subagent | true | false | false | false |
| verifier | Subagent | true | false | true | false |

The target axes match the accepted ADR's table (ADR-0068:154-167). The Ctrl+A set changed from {build, plan, general, explore, research, security-review} to {general, plan, research, security-review}; the baseline set is recorded at ADR-0068:56-58, and the implementation filters on resolved_axes().0, not hidden (crates/codegg-tui/src/app/mod.rs:6975-6990). Thus build remains the default but is not selectable, and explore remains spawnable but is not selectable.

## 4. Spawn refusal transcript

Local command: CARGO_BUILD_JOBS=2 cargo test -p codegg --lib non_spawnable_agent_is_refused_before_task_or_run_creation -- --nocapture

Observed: running 1 test; tool::task::tests::non_spawnable_agent_is_refused_before_task_or_run_creation ... ok; 1 passed; 0 failed.

The test at src/tool/task.rs:4156-4190 sets the model schema enum to the configured spawnable set, attempts to spawn selectable-only plan, asserts a typed ToolError::Permission, then asserts the in-memory task table and durable AgentRun store are both empty. Production checks the spawnable set before creating the task/run (src/tool/task.rs:3108-3113).

## 5. Guard and local verification evidence

Generated built-ins and roster guard, executed locally:

python3 scripts/generate_builtin_agents.py --check && python3 scripts/check_agent_roster_consistency.py --self-test && python3 scripts/check_agent_roster_consistency.py

Observed output: generator checked 10 definitions and reported all checks passed; self-test printed “ok: matching roster accepted”, “ok: mismatched builtin axis rejected”, “self-test passed”; real guard reported “agent roster consistency guard passed (10 builtins)”.

Other local evidence:

- cargo fmt --all -- --check — passed.
- Earlier focused tests — cargo test -p codegg --lib agent:: (552 passed), cargo test -p codegg --lib tool::task (23 passed, including the refusal case), and cargo test -p codegg --lib headless (4 passed).
- TUI selection tests — 3 validate_agent_select tests and 3 cursor_policy_tests passed; agent-dialog and template-dialog focused tests each reported 3 passed.
- Full `cargo test -p codegg-tui` (parent pass, 2026-11-28) — every target green
  except the eight pre-existing `tui_render` members declared out of scope before
  this milestone started: library 3,352 passed / 0 failed / 1 ignored; `core_daemon`
  56 / 0; three further targets at 6, 6 and 56 passed / 0 failed. `tui_render`
  itself is 1,250 passed / 8 failed, unchanged from the pre-existing set.
- Required `CARGO_BUILD_JOBS=2 scripts/verify.sh quick` — **passed**
  (`QUICK_EXIT=0`) on 2026-11-28 in the parent session. Two earlier attempts
  failed for real reasons, not noise: `check_comment_budget.py` rejected the
  corpus (banked twice — once for the advisor line's growth, once for this
  record's corrective comments), and once past that guard the workspace
  `cargo check --all-targets` could not compile 22 `Agent` struct literals in
  test fixtures (§7.1). The budget failure had been masking a compile error
  behind it, because quick stops at the first failing guard.

## 6. Remaining risk / disposition

No roster or permission-policy change remains identified. The canonical gate is
green. Both defects in §7 are composition defects rather than policy defects: an
axis added to the struct without every constructor, and a roster check that could
not distinguish "no roster configured" from "no agent is spawnable". Neither
changed the target axes, the builtin table, or any permission rule. The residual
risk is the boundary this milestone deliberately left in place, recorded in §7.3:
the scheduler's direct dispatch and the collaboration-route validation never pass
through `TaskTool`, so `subagent` is not re-checked there.

## 7. Parent corrective pass (2026-11-28)

**7.1 — twenty-two constructors missed the new fields.** Adding `selectable`,
`subagent` and `default` to `Agent` broke every struct literal that did not
initialise them. `cargo check --workspace --all-targets` reported 22 such literals
across 10 files, all in test support: `tests/agent_loop/agent_loop_harness.inc`
(13), and one each in `causal_active_m005.inc`, `delegated_transcript.inc`,
`subagent.inc`, `workspace_root_execution_authority.inc`,
`causal_observe_replay.inc`,
`tests/session_family/delegated_transcript_catalog.inc`,
`tests/composed_two_agent_race_m011.rs`, `tests/common/session_replay.rs` and
`tests/config_provider/search_backend_eggsearch.inc`. Each was given the axes its
own `mode` projects (Primary -> selectable, Subagent -> subagent, All -> both),
which is exactly what the compatibility projection would have derived, so no
fixture changed meaning. The worker did not see this because quick stopped earlier,
at the comment-budget guard.

**7.2 — an unconfigured roster refused every spawn.** The refusal added at
`src/tool/task.rs` tested the agent name against `spawnable_agents`, and `new()`
leaves that list empty. Both production constructors do supply the pool's set
(`src/tool/factory.rs:406`, `src/agent/worker.rs:1889`), so no shipped path was
affected; but any tool built without one refused *every* agent, and its schema
advertised `"enum": []`, a constraint no value satisfies. Three pre-existing
harness tests failed on it (`test_task_tool_async_safety`,
`test_task_tool_integration_with_subagent`, `test_task_tool_denied_tools_passthrough`).
The distinction now made explicit is "no roster configured" versus "no agent is
spawnable": the empty list omits the `enum` and does not fire the refusal, while a
configured list still refuses before any task row or durable `AgentRun` exists.
`an_unconfigured_roster_advertises_nothing_and_refuses_nothing` pins both halves,
and `non_spawnable_agent_is_refused_before_task_or_run_creation` still pins the
configured refusal.

**7.3 — the enforcement boundary, named.** The spawn refusal is a `TaskTool`
boundary, not a daemon-wide one. A job the scheduler dispatches directly
(`src/scheduler/executors.rs`) and a collaboration route's agent reference
(`src/core/daemon.rs`, shape validation in
`crates/codegg-core/src/collaboration/validation.rs`) are constructed from an
already-resolved agent name and never pass through `TaskTool::execute`, so
`subagent` is not re-checked there. Those paths are host- or operator-initiated
rather than model-initiated; the axis bounds what a model may spawn. This is a
recorded boundary, not an exemption: validating a scheduled job's agent at
schedule-creation time is a named follow-up, and the same paragraph now appears in
`architecture/agent.md` so the next reader does not infer a daemon-wide check.
