# ADR-0068: Agent Roster Axes Are Declared, Enforced, and User-Extensible

Status: accepted

Date: 2026-11-28

Decision owners: project maintainers

Related specification sections:

- `plans/000-long-term-specification.md` §4.2 (Explicit ownership)
- `plans/000-long-term-specification.md` §4.6 (Progressive disclosure)
- `plans/001-terminology-and-domain-model.md` §7 (Agent terms)

Affected subsystem roadmap:

- `plans/subsystems/agent-roster-roadmap.md` (milestones M001, M002)

Related ADRs:

- `plans/adrs/ADR-0002-agent-run-worktree-isolation-and-control.md` (accepted) —
  owns how a delegated run is bound to a checkout. This ADR decides **who may be
  spawned**, not what a spawned run may write.
- `plans/adrs/ADR-0041-subagent-run-addressing-and-human-interaction-authority.md`
  (accepted) — owns whom a human can address once a run exists. This ADR decides
  whether the run could be created at all.
- `plans/adrs/ADR-0043-session-owned-subagent-lifecycle-projection.md` (accepted) —
  owns how a child appears in a frontend. It does not gate selection.
- `plans/adrs/ADR-0059-research-runtime-ownership.md` (accepted) — owns the
  research coordinator. This ADR decides that `research` may be both selectable
  and spawnable; ADR-0059 still owns what the coordinator does.
- `plans/adrs/ADR-0069-verification-authority-is-classification-bound-execution.md`
  (proposed) — the companion decision about what a verifier may *execute*.

## Context

An agent today declares itself with one enum and one boolean: `mode`
(`Primary` | `Subagent` | `All`) and `hidden`. Four surfaces consume those
fields, and they disagree.

1. **The Ctrl+A cycle** filters `!hidden` only
   (`crates/codegg-tui/src/app/mod.rs`, `cycle_agent`). It ignores `mode`
   entirely.
2. **The `/agents` browse surface** uses `AgentRegistry::list_visible()`, which
   is the same `!hidden` filter.
3. **`AgentRegistry::list_spawnable()`** filters `Subagent | All` and documents
   itself as "spawnable via `task`", but has **no production caller**. Its only
   reference is its own unit test.
4. **The spawn path** validates the name in the child worker against the **full**
   roster (`src/agent/worker.rs`: `agents.iter().find(|a| a.name == *agent_name)
   .ok_or_else(|| format!("Agent '{}' not found", agent_name))`). Neither `mode`
   nor `hidden` is consulted.

The measured consequences at baseline `77f32ebed`:

- The Ctrl+A cycle offers six agents: `build`, `plan`, `general`, `explore`,
  `research`, `security-review`. `build` — the session default — and
  `explore` are both in it, and neither should be a user-facing choice.
- `task({agent:"compaction"})` resolves. `compaction` declares `"*" = "deny"`,
  so the child starts with no tools rather than being refused.
- `task({agent:"plan"})` resolves, starting a `Primary`-mode agent as a child.
- `verifier` is `hidden = true` although host orchestration addresses it by
  name (`src/agent/convergence.rs`: `const VERIFIER_AGENT: &str = "verifier"`;
  `src/acp.rs`: `safe_task_spawn_agent`).
- The `task` tool's `agent` parameter is a bare string with no enum and no
  roster (`src/tool/task.rs`, the `agent` property). The only roster-derived
  guidance anywhere in the system prompt is a single addendum for `research`
  (`src/agent/prompt.rs`: `a.name == "research"`).
- No surface declares **which agent a new session starts with** except
  `find_default_agent`, which prefers the literal name `"build"`
  (`src/agent/file_agents.rs`).

So the schema conflates three independent questions into one enum plus an
overloaded boolean: *may the user choose it*, *may the model spawn it*, and *is
it the default*. `hidden` is doing duty as a fourth, presentation-only concern,
and it is the only field the switch chord actually reads.

## Decision drivers

- A user must be able to predict what Ctrl+A offers, and that set must not be a
  side effect of whether an agent is listed for browsing.
- The model must not be able to spawn an agent the schema does not offer, and it
  must be told what it *can* spawn rather than guessing a string.
- The session default must be declared, not inferred from a name literal.
- Project and user agent configuration already supports `extends` overlays;
  whichever axes exist must be overridable by an overlay without a second source
  of truth.
- Existing operator configuration must keep loading.

## Considered options

### Option A — Keep `mode`, fix `hidden` semantics in place

Make `cycle_agent` filter `Primary | All` instead of `!hidden`, and call
`list_spawnable()` from the tool boundary.

Benefits: smallest possible change; no new fields; no migration. Costs: still no
way to express "the default agent is not user-selectable" (`build` must be
either in the cycle or not the default), and `hidden` remains overloaded between
"don't browse it" and "don't offer it". Failure mode: the next agent added picks
whichever two fields happen to be nearby, and the four surfaces drift again.

### Option B — Two declared booleans, keep `hidden`

`selectable` and `subagent`, with the default still inferred from a preferred
name.

Benefits: separates the two axes the user names. Costs: the default stays a name
literal, so `build` can only be the default by being spelled in Rust. Failure
mode: a rename silently changes the session-start agent.

### Option C — Three declared axes, `mode` becomes a compatibility projection (chosen)

An agent declares `selectable`, `subagent`, and `default`. `mode` keeps
parsing and projects onto the first two; an explicit axis wins over the
projection so an `extends` overlay can flip one axis without restating the
other. `hidden` stops being an authority gate and becomes presentation-only.

## Decision

An agent declares three independent axes:

```toml
[agent]
selectable = true   # may be chosen as the session agent (Ctrl+A cycle, pickers)
subagent   = true   # may be named by task.agent
default    = false  # session-start agent when no selection exists
```

Rules:

1. **Each axis is enforced at its own boundary, and only there.**
   `selectable` is enforced where a session agent is selected (the TUI cycle and
   picker, daemon session selection, headless `--agent`, ACP). `subagent` is
   enforced at child submission and refusal happens **before** the durable
   `AgentRun` record is created. `default` is read only by session bootstrap.
2. **`hidden` is presentation-only.** It hides an agent from browse surfaces
   and task rows. It MUST NOT gate the Ctrl+A cycle, and it MUST NOT gate
   spawning.
3. **`mode` is a compatibility projection.** `Primary` → selectable only;
   `Subagent` → subagent only; `All` → both. An explicitly present axis wins
   over `mode`; a document declaring both is not an error.
4. **Exactly one agent may be `default = true`.** Zero is permitted (the first
   selectable agent is used); more than one is a load diagnostic.
5. **The spawnable set is disclosed.** The `task` tool's `agent` parameter is
   an enum derived from the `subagent` set, and the orchestrator's system prompt
   names the same set. A set the model cannot see is a set it cannot use.
6. **A refusal is typed and early.** Naming a non-subagent agent returns a
   specific refusal at the tool boundary; it is never an "Agent not found" from
   the child, and never a child that starts and can do nothing.

Target defaults for the builtin roster:

| Agent | selectable | subagent | default |
|---|---|---|---|
| `build` | no | no | **yes** |
| `plan` | yes | no | no |
| `general` | yes | yes | no |
| `research` | yes | yes | no |
| `security-review` | yes | yes | no |
| `explore` | no | yes | no |
| `verifier` | no | yes | no |
| `summary`, `title`, `compaction` | no | no | no |

`general`, `plan`, `research` and `security-review` are therefore the four
agents the Ctrl+A cycle offers. `build` remains the session default while being
unselectable; `explore` remains spawnable while being unselectable.

## Consequences

**Positive.** Each question has one field and one enforcement point. The switch
chord cannot drift into a browsing filter. The model is told what it may spawn
and cannot spawn anything else. Adding an agent no longer means editing Rust
string literals in five places. A user can create an agent and decide
independently whether it is switchable, spawnable, or both.

**Negative.** Three booleans plus a deprecated enum is more surface than one
enum. Existing configurations that relied on `hidden` keeping an agent out of
Ctrl+A will see that agent appear (or disappear) differently once `selectable`
is authoritative — the migration must therefore state the old→new mapping per
builtin.

**Neutral.** `mode` remains readable indefinitely; removing it is a separate,
later decision. `hidden` keeps its current meaning on browse surfaces.

## Compatibility and migration

- Loading a document that declares only `mode` is unchanged; the projection
  fills the axes. A document that declares only axes is also valid.
- A document that declares both is resolved in favour of the axes, so an
  `extends` overlay can override one axis of a base agent.
- Absent axes default from the projection, and absent everything defaults to
  today's `mode` default (`Primary`), so an unmodified project agent keeps its
  behaviour.
- `plans/001-terminology-and-domain-model.md` §14 governs any rename. This ADR
  introduces field names, not domain terms, so the mapping table is the ADR's
  own.
- No storage migration: agent documents are files, and no persisted record
  carries `mode`.

## Security and reliability implications

- Enforcement must fail closed. An agent whose axes cannot be resolved is not
  selectable and not spawnable; it is not treated as `All`.
- The early refusal is an authority boundary, not a convenience: a non-subagent
  agent is not merely discouraged, it is refused before any durable record is
  created.
- Making `selectable` authoritative can *widen* what Ctrl+A offers if a
  previously `hidden` agent is marked selectable. The migration table is the
  review artifact for that.

## Verification

- A guard asserts every builtin agent's declared axes match the target table, and
  that exactly one agent declares `default`.
- A test asserts every non-selectable builtin is absent from the cycle input and
  every selectable one is present.
- A test asserts `task({agent})` with a non-subagent name is refused before a
  durable run exists.
- A test asserts the `agent` schema enum equals the `subagent` set.
- A migration test loads a `mode`-only document, an axes-only document, and a
  document declaring both with `extends`, and asserts the resolved axes.

## Supersession

None. This ADR does not supersede any accepted decision. If accepted it should
be revisited when the `mode` projection is removed.
