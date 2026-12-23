# Agent Roster and Verification Capability Roadmap

Status: closed 2026-11-28 — M001–M005 closed; M003 carries two recorded deviations and M005 five

Long-term references:

- `plans/000-long-term-specification.md` §4.2 (Explicit ownership)
- `plans/000-long-term-specification.md` §4.6 (Progressive disclosure)
- `plans/000-long-term-specification.md` §27 (Security requirements)
- `plans/001-terminology-and-domain-model.md` §7 (Agent terms)
- `plans/001-terminology-and-domain-model.md` §14 (Compatibility mapping)

Related ADRs:

- `plans/adrs/ADR-0068-agent-roster-axes-are-declared-and-enforced.md` (accepted 2026-11-28)
- `plans/adrs/ADR-0069-verification-authority-is-classification-bound-execution.md`
  (accepted 2026-11-28)
- `plans/adrs/ADR-0045-command-syntax-and-execution-authority.md` (accepted;
  consumed, not changed)
- `plans/adrs/ADR-0059-research-runtime-ownership.md` (accepted; consumed by M004)
- `plans/adrs/ADR-0041-subagent-run-addressing-and-human-interaction-authority.md`
  (accepted; boundaries preserved)

## 1. Purpose and ownership boundary

This workstream decides **which agents exist, who may select them, who may spawn
them, and what a spawned one may execute**. It owns:

- the declaration schema for agent selectability, spawnability and default;
- every surface that consumes those declarations (Ctrl+A cycle, agent pickers,
  the `/agents` browse surface, daemon session selection, headless `--agent`,
  ACP, the mention picker, the `task` tool's `agent` parameter);
- the capability class that bounds a verifying agent's execution;
- the prompt text that discloses the spawnable set to a model.

It does **not** own: how a delegated run is bound to a checkout (ADR-0002), how a
child is addressed or cancelled once running (ADR-0041), how a child is projected
to a frontend (ADR-0043), what the research or security coordinators do
(ADR-0059 and the security runtime), or how a command is classified
(ADR-0045). Those are consumed as interfaces.

## 2. Work classification

**Invariants**

- I1 — A declared axis is enforced at exactly one owning boundary, and no other
  surface re-derives it.
- I2 — A non-spawnable agent is refused **before** a durable `AgentRun` record
  exists, and the refusal names the reason.
- I3 — `hidden` never grants or removes authority. It is presentation only.
- I4 — A capability class never widens an explicit `deny`.
- I5 — An unclassifiable execution request under a non-`full` class is refused,
  not asked and not allowed.
- I6 — The spawnable set the model is told about equals the set the tool accepts.

**Capabilities**

- C1 — A user can switch between `general`, `plan`, `research` and
  `security-review` with Ctrl+A, and is offered nothing else.
- C2 — A user can define a new switchable agent in their own configuration, or
  alter an existing one, without editing Rust.
- C3 — `verifier` can run the checks it is asked to verify.
- C4 — A `research` or `security-review` spawned as a subagent gets the same
  host-owned preparation as when selected as the session agent.

**Infrastructure**

- The capability class resolver and its classification binding.
- The roster-disclosure prompt block.
- The guards that keep the axes and the prompt in sync.

**Polish**

- Centralising agent-name literals.
- Reconcile or delete the orphaned `assets/prompts/contracts/` documents.
- The primary agent's output contract.

## 3. Non-goals

- **No new roster field beyond the three axes.** A fourth axis (colour, group,
  ordering) is not part of this work.
- **No removal of `mode`.** It stays as a compatibility projection. Removing it
  is a later decision with its own migration.
- **No per-agent model or provider change.** Model resolution is untouched.
- **No new permission level.** `allow`, `ask` and `deny` keep their
  meanings; the capability class supplies defaults, it does not add a level.
- **No second command classifier.** `verify` consumes the existing one.
- **No change to the research or security coordinator's internal behaviour.**
  M004 changes where it runs, not what it does.
- **No plugin-contributed agents.** Plugin agents are a separate surface.
- **No desktop frontend agent picker.** The desktops consume the same daemon
  projection; adding a picker there is out of scope.

## 4. Current state (repository evidence)

At baseline `77f32ebed`, ten builtin agents are declared in `assets/agents/` and
compiled into `src/agent/builtins/generated.rs` by
`scripts/generate_builtin_agents.py`.

Four surfaces consume the roster and disagree:

| Surface | Filter actually applied | Location |
|---|---|---|
| Ctrl+A cycle | not hidden | `crates/codegg-tui/src/app/mod.rs`, `cycle_agent` |
| `/agents` browse | not hidden | `AgentRegistry::list_visible` |
| Documented spawn set | Subagent or All — **no production caller** | `AgentRegistry::list_spawnable` |
| Actual spawn | name exists in the **full** roster | `src/agent/worker.rs` |

Additional measured facts:

- The `task` tool's `agent` property is a plain string with the description
  "Agent to use (default: general, action=spawn)" — no enum, no roster.
- The only roster-derived prompt block is a `research` addendum gated on
  `ctx.agents` containing an agent named `research` and on `task` being
  present (`src/agent/prompt.rs`). Inside a `research` child the same condition
  holds, so that child's own prompt tells it to spawn `research`.
- `agent_name == "plan"` decides plan mode, in two places
  (`src/agent/worker.rs`).
- `find_default_agent` prefers the literal `build`
  (`src/agent/file_agents.rs`).
- `assets/prompts/contracts/primary.md` and `subagent.md` are referenced by no
  `.rs`, `.py`, `.sh` or `.toml` file in the repository.
- `verifier.toml` denies `bash`, `test`, `git`, `python_script`,
  `repo_fetch`, `research`, `webfetch` and `websearch`.
- `agent/convergence.rs` declares `VERIFIER_AGENT` and accepts a free-form
  `verifier_agent` override from tool input with no validation.
- `src/agent/worker.rs` mentions `runtime_kind` once, in a tracing call.
  `PreparedSpecializedRuntime` is constructed only in
  `src/agent/turn_runtime.rs`.

### Audit findings carried into this roadmap

| ID | Finding | Milestone |
|---|---|---|
| F1 | `semantic_verifier` has no arm in `role_contract` or `subagent_output_contract`, so the verifier's prompt says it is an implementation agent that should make targeted changes | M003 |
| F2 | `research`'s own prompt tells it to spawn a `research` subagent | M001 |
| F3 | `contracts/subagent.md` says subagents cannot spawn although `general` and `research` set `task = "allow"` | M005 |
| F4 | `runtime_kind` is inert on the delegated path, so spawned `research` and `security-review` get no host preparation | M004 |
| F5 | The primary `build` agent receives the subagent output contract for role `executor` | M005 |
| F6 | The two contract prompt assets are orphaned and stale | M005 |
| F7 | The `converge` action's `verifier_agent` accepts any name | M003 |
| F8 | The spawnable set is undisclosed to the model | M001 |
| F9 | Agent names appear as string literals in six Rust sites | M005 |
| F10 | `mode` is not enforced on the spawn path | M001 |
| F11 | The Ctrl+A cycle filters `hidden`, not the declared axes | M001 |
| F12 | `verifier` cannot execute, so it cannot verify | M003 |
| F13 | The `build` agent's "full permissions" description is not backed by an explicit grant for every tool | M001 |

## 5. Target architecture

```text
assets/agents/*.toml                    user / project agent documents
  selectable / subagent / default         (extends overlays allowed)
  capability = read | verify | full
        |                                        |
        v                                        v
  Agent { selectable, subagent, default, capability }
        |                    |                        |
        v                    v                        v
  selection surfaces    task.agent enum        permission resolution
  (Ctrl+A, pickers,     + prompt roster block  + classification-bound
   daemon, headless,                            execution for the verify class
   ACP)
```

One declaration, one enforcement point per axis, one disclosed set.

## 6. Dependency graph

| Edge | Kind | Note |
|---|---|---|
| ADR-0068 accepted to M001 | **hard** | The schema cannot be implemented before the axes are decided. |
| ADR-0069 accepted to M003 | **hard** | The capability class is the decision. |
| M001 to M002 | **hard** | M002 adds user-authored agents to the schema M001 establishes. |
| M001 to M004 | **hard** | M004 needs `research` and `security-review` to be spawnable. |
| M001 to M005 | **hard** | The disclosed set and the literal centralisation share M001's module. |
| M003 to M004 | **soft** | Independent boundaries; either order works. M004 must not weaken M003's refusal. |
| M001 to M003 | **interface** | `capability` is declared in the same document schema. If M001 slips, M003 can add the field through the existing loader, but the two must not declare it twice. |

M004 and M005 are independently droppable: M001 to M003 remain coherent without
them.

## 7. Milestones

### M001 — Declare and enforce the roster axes

**Class:** invariant, with a capability half (the Ctrl+A set changes).

**Objective:** every declared axis is enforced at exactly one boundary, the
spawnable set is refused correctly and disclosed to the model, and the builtin
roster matches the target table in ADR-0068.

**Dependencies:** ADR-0068 accepted.

**Deliverable boundary:** the agent document schema, the loader projection, the
five selection surfaces, the spawn refusal, the `task.agent` enum, one prompt
roster block, and the guards that keep them equal. No new agent, no permission
change.

**Exit conditions:** the four selectable builtins are exactly the Ctrl+A set; a
non-subagent spawn is refused before the durable record; the schema enum equals
the disclosed set; a guard fails when the three drift.

### M002 — User-authored selectable agents

**Class:** capability.

**Objective:** a user or project can create an agent, decide its axes, and switch
to it with Ctrl+A.

**Dependencies:** M001 hard.

**Deliverable boundary:** `extends` overlay semantics for the axes, validation
diagnostics, the picker and browse surfaces reading the same declaration, and
documentation. No plugin agents.

**Exit conditions:** a project agent file declaring `selectable = true` appears
in Ctrl+A and in the picker; a malformed declaration produces a diagnostic and
fails closed; an override of one axis from a base agent works.

### M003 — Verification execution authority

**Class:** capability, with an invariant half (the mutation refusal).

**Objective:** `verifier` can run the checks it verifies, and still cannot
mutate.

**Dependencies:** ADR-0069 accepted; M001 as an interface.

**Deliverable boundary:** the `capability` field, the classification binding for
`test`, `bash`, `job` and `python_script`, the mutation-refusal tests, the
`semantic_verifier` contract arms (F1), and `verifier_agent` validation (F7).
No new classifier, and no general script escape hatch: an arbitrary
`bash script.sh` stays refused, which is ADR-0069's recorded limit.

**Exit conditions:** a `verify` agent runs each read-only command family and a
managed `python_script` whose executable the allow rules place, and is refused a
mutating command; a `read` agent is refused execution entirely; the verifier's
resolved prompt no longer describes an implementation agent; `converge` refuses
a verifier name that does not carry the verifier contract.

### M004 — Specialized runtime on the delegated path

**Class:** capability.

**Objective:** a spawned `research` or `security-review` gets the same host-owned
preparation and finalization it gets when selected as the session agent, or the
roadmap records explicitly that it does not.

**Dependencies:** M001 hard; M003 soft.

**Deliverable boundary:** `runtime_kind` dispatch at the delegated boundary,
reusing `PreparedSpecializedRuntime`, `coordinate_research` and `finalize`. If
the preparation cannot be made available on that path, the milestone's stop
condition requires excluding those agents from the spawnable set instead —
recorded, not improvised.

**Exit conditions:** a spawned `research` run's transcript contains the
host-validated evidence ledger, or the agent is not spawnable and the prompt no
longer advertises it.

### M005 — Prompt and contract reconciliation

**Class:** polish, with one correctness item (F5).

**Objective:** the prompt no longer states things that are false.

**Dependencies:** M001 hard.

**Deliverable boundary:** the primary agent's output contract, the orphaned
contract documents, and the name literals. No behaviour change beyond the
contract text.

**Exit conditions:** the primary agent no longer receives a subagent output
contract; no unreferenced prompt asset remains; the name literals are constants
or derived from `role` or `capability`.

## 8. Cross-cutting requirements

- **Storage:** none. Agent documents are files; no persisted record carries
  `mode`, `hidden` or the axes.
- **Protocol:** the `task` tool's JSON schema changes (enum). This is a
  model-facing contract, not a wire protocol; no migration.
- **Security:** every refusal fails closed. The capability class never widens an
  explicit deny. `job` admission must be recorded in
  `docs/execution-ownership.toml`.
- **Concurrency:** none. Roster resolution is per-session and read-only.
- **Observability:** a refused spawn must be visible as a typed tool error, not a
  child that starts and fails.
- **Docs:** `architecture/agent.md` describes `list_primary` and
  `list_spawnable`; it must describe the axes instead once they are
  authoritative.

## 9. Verification strategy

- Focused unit tests per boundary, listed in each plan's §10.
- One guard, `scripts/check_agent_roster_consistency.py`, with `--self-test`,
  asserting: the builtin target table; exactly one `default`; the `task` enum
  equals the `subagent` set; the prompt roster block equals the same set; every
  builtin `role` has an explicit arm in both contract functions.
- A migration test for `mode`-only, axes-only, and mixed documents.
- `scripts/verify.sh scoped` while iterating, `quick` before handoff.

## 10. Risks and decision points

- **D1 — accepting ADR-0068** changes what Ctrl+A offers. This is the intended
  capability change and the reason the migration table exists.
- **D2 — accepting ADR-0069** widens `verifier`. The mutation-refusal test is the
  control; if it cannot be written, M003 stops rather than ships a partly-bounded
  grant.
- **D3 — M004's fallback.** If the specialized runtime cannot run on the delegated
  path, the coherent alternative is excluding those agents from the spawnable set.
  That contradicts the M001 target table and therefore needs an ADR-0068
  amendment, not a quiet exception.
- **Risk — a third execution posture.** `verify` is easy to over-read.
  "Non-mutating" means "not source-mutating": `cargo test` writes `target/`.
- **Risk — plugin agents.** They will eventually need the same axes; this roadmap
  deliberately leaves a hole and names it.

## 11. Completion definition

Closed when all five milestones have closure records and:

- the Ctrl+A set is exactly `general`, `plan`, `research` and
  `security-review`;
- a user-authored agent is switchable;
- a `verify` agent can execute a read-only check and is refused a mutating one;
- no spawn can produce a child with no tools or an unrequested primary;
- the prompt's statement of the spawnable set is mechanically equal to the set
  the tool accepts.

## 12. Milestone status table

| Milestone | Status | Implementation plan | Closure record | Blocker |
|---|---|---|---|---|
| M001 roster axes and enforcement | closed 2026-11-28 | `plans/implementation/agent-roster/001-roster-axes-and-enforcement.md` | `plans/closure/agent-roster/001-status.md` | none |
| M002 selectable agent customization | closed 2026-11-28 | `plans/implementation/agent-roster/002-selectable-agent-customization.md` | `plans/closure/agent-roster/002-status.md` | none |
| M003 verification execution authority | closed 2026-11-28 with two recorded deviations | `plans/implementation/agent-roster/003-verification-execution-authority.md` | `plans/closure/agent-roster/003-status.md` | none — ADR-0069 rule 6 (executed evidence) scoped to a separate decision; `python_script` withheld from `verify` |
| M004 specialized runtime on the delegated path | closed 2026-11-28 | `plans/implementation/agent-roster/004-specialized-runtime-on-the-delegated-path.md` | `plans/closure/agent-roster/004-status.md` | none — M003 soft, unmet and not required |
| M005 prompt and contract reconciliation | closed 2026-11-28 with five recorded deviations | `plans/implementation/agent-roster/005-prompt-and-contract-reconciliation.md` | `plans/closure/agent-roster/005-status.md` | none — §10's typed default refusal not implemented (keeps M002's fallback chain); site counts re-measured at three production and twenty-one test |
