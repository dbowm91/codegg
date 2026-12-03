# Agent Roster Milestone 001 — Roster Axes and Enforcement

Status: ready for handoff
Repository baseline: `77f32ebed`

Source roadmap: `plans/subsystems/agent-roster-roadmap.md` §7 (M001)
Long-term requirements:
- `plans/000-long-term-specification.md` §4.2 (Explicit ownership)
- `plans/000-long-term-specification.md` §4.6 (Progressive disclosure)
- `plans/001-terminology-and-domain-model.md` §7 (Agent terms)

Applicable ADRs:
- `plans/adrs/ADR-0068-agent-roster-axes-are-declared-and-enforced.md` (proposed — **must be accepted before handoff**)
- `plans/adrs/ADR-0041-subagent-run-addressing-and-human-interaction-authority.md` (boundary preserved)

Primary class: **invariant**

## 1. Objective

Make the declared roster axes authoritative. After this milestone exactly one
surface decides each of: whether a user may select an agent, whether the model may
spawn it, and which agent a new session starts with — and the set the model is
told it may spawn is mechanically equal to the set the tool accepts.

## 2. Why this milestone is ready

Nothing gates it except the ADR. The repository already has:

- a single place each agent is declared (`assets/agents/*.toml`) and a generator
  that validates the schema (`scripts/generate_builtin_agents.py`, which already
  refuses an unknown `mode` value);
- every consuming surface in one workspace, so a rename is a compiler error rather
  than a search;
- `list_spawnable()` already written with the intended filter, so the enforcement
  half is a caller plus a refusal, not a new query;
- an existing precedent for "declared axis, enforced at one boundary" in
  `git_read_only`.

## 3. Current implementation evidence

- `Agent` carries `mode: AgentMode` and `hidden: bool`
  (`src/agent/definition.rs`). `AgentMode` is `Primary` | `Subagent` |
  `All` with `Primary` as the serde default.
- `AgentRegistry::list_visible()` filters `!hidden`;
  `list_primary()` filters `Primary | All`; `list_spawnable()` filters
  `Subagent | All`. Only `list_visible()` has a production caller, and its
  caller is the TUI `/agents` command.
- `cycle_agent` (`crates/codegg-tui/src/app/mod.rs`) filters `!hidden`
  directly over the local agent vector — it does not call the registry at all.
- `src/agent/mention.rs` `filter_agents` applies no mode or hidden filter.
- `src/tool/task.rs` declares `agent` as `{"type":"string", ...}` and reads
  it with `input["agent"].as_str().unwrap_or("general")`.
- `src/agent/worker.rs` validates the name against the full roster and returns
  `Agent '{}' not found`; this is the only name check on the spawn path, and it
  happens in the child.
- `src/agent/prompt.rs` injects one roster-derived block, gated on a literal
  `research` name.
- `find_default_agent` (`src/agent/file_agents.rs`) prefers the literal
  `build`, then the first non-hidden agent, then the first agent.
- `src/headless.rs` and `src/exec.rs` each validate `--agent` against the
  full agent list by name.
- `src/core/daemon_turns.rs` carries the selected agent name into the turn.

## 4. Invariants that must not regress

- **I1** — one enforcement point per axis; no surface re-derives the set.
- **I2** — a non-spawnable name is refused **before** `create_or_get` creates a
  durable `AgentRun`.
- **I3** — `hidden` removes authority from nothing. Removing every `hidden`
  flag in the tree must not change what any agent can do.
- **I6** — the schema enum, the prompt block, and the refusal set are the same
  set.
- No agent's effective tool authority changes in this milestone. This is a
  selection/authority *routing* change, not a permission change.

## 5. Scope

**In:** the `Agent` fields and their serde shape; the loader projection from
`mode`; the builtin TOML target table; the selection surfaces; the spawn
refusal; the `task` schema enum; one prompt roster block; the guard; the
`build` grant statement.

**Out:** any new agent; any permission or capability change (that is M003); user
authoring ergonomics beyond what the loader already does (M002); removal of
`mode`; plugin agents; the desktop picker.

## 6. Required production changes

**Core / domain (`src/agent/definition.rs`).** Add `selectable: bool`,
`subagent: bool`, `default: bool` (all `#[serde(default)]`). Keep
`mode` as a parsed input that projects onto the axes when the axis is absent.
Add a resolver `fn resolved_axes(&self) -> (bool, bool, bool)` so every consumer
asks one function instead of reading fields. `hidden` keeps its field and its
browse meaning.

**Loader (`src/agent/file_agents.rs`).** Apply the projection during document
load, and in the `extends` merge let an explicitly declared axis win over the
inherited projection. Emit a load diagnostic when more than one agent declares
`default = true`. Replace `find_default_agent`'s `build` preference with a
`default` lookup, falling back to the first `selectable` agent.

**Registry (`src/agent/registry.rs`).** Keep `list_visible` and
`list_primary`; make `list_spawnable` the single spawn query and give it a
production caller. Delete `list_primary` only if no caller remains — it is
referenced by `architecture/agent.md`, which must be updated either way.

**Tool boundary (`src/tool/task.rs`).** Accept a spawnable-name set on
`TaskTool` (constructed in `src/tool/factory.rs` and
`src/agent/worker.rs`) and refuse a name outside it **before** `create_or_get`.
Derive the `agent` property's `enum` from the same set. The refusal must be a
typed error naming the reason, not the child's "not found".

**Prompt (`src/agent/prompt.rs`).** Replace the `research`-only addendum with
one roster block listing the disclosed set with each agent's declared
description, gated on `task` being present and on the *current* agent not being
a child of that same set (F2). Remove the literal `a.name == "research"`
condition.

**Frontends.** `cycle_agent` and the picker read `selectable` instead of
`!hidden`. The `/agents` browse surface keeps reading `!hidden` and gains a
column naming the axes. The mention picker must not offer a non-selectable agent
as a session agent.

**Builtin documents.** Set the target table from ADR-0068 in
`assets/agents/*.toml` and regenerate `src/agent/builtins/generated.rs`.

**F13.** `build.toml` currently sets one explicit rule (`task = "allow"`) and
inherits everything else. The plan must state in §12 what `build`'s effective
grant is per tool after the config/session intersection, rather than repeating
"full permissions" from its description. If a needed tool resolves to `ask`
because no layer names it, record that as a finding and add the explicit rule —
do not widen the global default.

## 7. Ordered work packages

**W1 — schema and resolver.** Add the three fields and `resolved_axes()`; add
the projection; unit-test the three document shapes. *Acceptance:* a `mode`-only
document, an axes-only document, and a mixed document resolve to the expected
axes.

**W2 — builtin target table.** Rewrite the ten TOMLs, regenerate, and add the
guard. *Acceptance:* the guard fails when a builtin's axes differ from the ADR
table, and `--self-test` proves it.

**W3 — selection surfaces.** Update the Ctrl+A cycle, the picker, the mention
picker, daemon session selection, `headless.rs` and `exec.rs` to read
`selectable`. *Acceptance:* the cycle offers exactly four agents; a
non-selectable name is refused by `--agent`.

**W4 — spawn refusal.** Thread the spawnable set into `TaskTool`, refuse before
the durable record, and derive the schema enum. *Acceptance:* refusal precedes
row creation and the enum equals the set.

**W5 — prompt roster block.** Replace the addendum; delete the `research`
literal. *Acceptance:* a `research` child's prompt does not instruct it to
spawn `research`; a `build` prompt lists exactly the spawnable set.

**W6 — default and docs.** `find_default_agent` reads `default`; update
`architecture/agent.md` and the example config. *Acceptance:* a session with no
selection starts on the agent declaring `default`.

Serialization: W1 gates all; W3 and W4 touch disjoint files and may run in
parallel; W2 and W6 both touch `assets/agents/` and must be sequential.

## 8. Failure, cancellation, restart, contention semantics

- A refused spawn returns a tool error and creates no task, run, job, worktree or
  notification row. A retry with a valid name is unaffected.
- A malformed agent document must produce a diagnostic and **exclude** the agent
  from both axes rather than defaulting it to `All`.
- Restart: the axes are re-derived from files on load; nothing is persisted, so no
  restart migration exists.
- Contention: two agents declaring `default = true` is a load diagnostic, not a
  race; the first by sorted name wins deterministically and the diagnostic names
  both.

## 9. Compatibility and migration

- `mode` keeps parsing forever (absent a later ADR). A document that declares
  both resolves in favour of the axes.
- An `extends` overlay that declares one axis inherits the other from its base.
- Per-builtin behaviour change is exactly the ADR's target table; the diff is the
  review artifact.
- No storage, protocol or wire migration. The `task` schema change is
  model-facing only.

## 10. Required tests

- **Projection:** mode-only, axes-only, mixed, and `extends`-override documents.
- **Default:** zero-declared default falls back to the first selectable; two
  declared defaults produce a diagnostic and a deterministic winner.
- **Cycle:** the Ctrl+A set equals the four selectable builtins; removing
  `hidden` from every agent changes the cycle not at all (I3).
- **Spawn:** a non-spawnable name is refused and **no** `AgentRun` row exists
  after the refusal; a spawnable name still resolves.
- **Schema:** the `agent` property's `enum` equals the spawnable set.
- **Prompt:** the roster block lists exactly that set; a `research` child is not
  told to spawn itself.
- **Headless:** `--agent` with a non-selectable name is refused.

## 11. Required verification commands

```bash
python3 scripts/generate_builtin_agents.py --check
python3 scripts/check_agent_roster_consistency.py --self-test
python3 scripts/check_agent_roster_consistency.py
cargo test -p codegg --lib agent::
cargo test -p codegg --lib tool::task
cargo test -p codegg --lib headless
cargo test -p codegg-tui
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/agent.md` — replace the `list_primary`/`list_spawnable`
  description with the axes and their enforcement points.
- `codegg.example.jsonc` — the `switch_agent` binding and the agent schema
  fields.
- `docs/` — whatever surface documents agent configuration.
- The ADR's target table is the normative source; do not restate it.

## 13. Acceptance criteria

1. Ctrl+A offers exactly `general`, `plan`, `research`, `security-review`.
2. `build` is the session default and is not offered by the switch chord.
3. `explore` is spawnable and is not offered by the switch chord.
4. `task({agent:"plan"})`, `task({agent:"compaction"})` and
   `task({agent:"summary"})` are refused before any durable record exists.
5. The `agent` parameter is an enum equal to the disclosed set.
6. A `research` child's system prompt does not instruct it to spawn
   `research`.
7. Every guard above passes, and `verify.sh quick` is green.

## 14. Stop conditions

Report rather than improvise if:

- A surface consumes the roster that is not in §6 (stop and name it — the ADR's
  surface list is then incomplete).
- Making `subagent` authoritative would refuse a name that host orchestration
  currently spawns (for example a `converge` producer). The ADR's target table
  must be corrected first.
- `build`'s effective grant for a tool it needs resolves to `ask` and the fix
  would require widening a global default.
- Removing `hidden` from a surface changes behaviour beyond the cycle and the
  browse list.

## 15. Closure evidence required

- The guard's output plus its `--self-test` output.
- A recorded before/after of the Ctrl+A set.
- A test transcript showing the refusal precedes row creation.
- `verify.sh quick` output, labelled local.
- A migration table showing each builtin's old `mode`/`hidden` and new axes.

## 16. Handoff notes

- Do not accept ADR-0068 as part of this milestone; if it is still `proposed`,
  stop at W1 and report.
- `AgentMode` has a serde default of `Primary`. Keep it, or an agent document
  that omits everything changes behaviour.
- `subtlety` — the TUI keeps its own agent vector and does not consult the
  registry in `cycle_agent`. Update both or they will disagree the first time a
  project agent is added.
- Serialize against M003 if that milestone is in flight: both add a field to the
  same `[agent]` table.
