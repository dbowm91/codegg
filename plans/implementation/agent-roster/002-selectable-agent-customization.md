# Agent Roster Milestone 002 — User-Authored Selectable Agents

Status: ready for handoff — M001 closed 2026-11-28
Repository baseline: `77f32ebed`

Source roadmap: `plans/subsystems/agent-roster-roadmap.md` §7 (M002)
Long-term requirements:
- `plans/000-long-term-specification.md` §4.6 (Progressive disclosure)
- `plans/001-terminology-and-domain-model.md` §7 (Agent terms)
- `plans/001-terminology-and-domain-model.md` §14 (Compatibility mapping)

Applicable ADRs:
- `plans/adrs/ADR-0068-agent-roster-axes-are-declared-and-enforced.md` (accepted 2026-11-28)

Primary class: **capability**

## 1. Objective

Let a user or a project create an agent, decide whether it is switchable and
spawnable, and actually switch to it — without editing Rust or regenerating
builtins.

## 2. Why this milestone is ready

M001 establishes the axes and makes them authoritative. The loading machinery for
project and user agent files already exists (`load_agents_from_dir`, the
`extends` merge, `AgentRegistry::diagnostics`), and the registry test suite
already exercises a project file extending `security-review`. Nothing here
needs a new storage or protocol surface.

## 3. Current implementation evidence

- `src/agent/file_agents.rs` parses `[agent]` documents, keeps `extends` in
  a `spec`, and merges an overlay onto a base.
- `AgentRegistry::load_with_project_root` loads the project directory; the
  registry carries `diagnostics()` and `source_stack()`.
- `general.toml` and `build.toml` set `task = "allow"` with a comment
  explaining that dispatch is part of their scope — the same reasoning the axes
  must make explicit rather than implied.
- The TUI keeps a local agent vector (`agent_state.agents`) and a selected
  index; the daemon carries an agent name per turn
  (`src/core/daemon_turns.rs`).

## 4. Invariants that must not regress

- A user document cannot widen authority beyond session, config and hard-policy
  bounds — `apply_safety_envelope` keeps owning that.
- A malformed document fails closed: excluded from both axes, with a diagnostic,
  never defaulted to `All`.
- The set Ctrl+A offers equals the set the schema marks selectable, for builtin
  and user agents alike (I6 extended to user documents).

## 5. Scope

**In:** axis declaration and override in user/project documents; validation
diagnostics; picker/cycle parity for user agents; documentation; the example
config. Subagent documents are the same document kind and already authorable, so
altering a subagent's definition is in scope by inheritance: M002 widens what an
author can **declare** (whether a document is selectable, a subagent, or the
default), and adds no second authoring mechanism.

**Out:** plugin-contributed agents; a desktop picker; agent authoring UI;
marketplace/distribution; any change to `extends` semantics beyond the axes.

## 6. Required production changes

**Loader.** Accept the three axes in project and user documents; on `extends`,
let a declared axis override the base's; record the winning source in
`source_stack` so a user can see where an axis came from.

**Validation.** Reject, with a diagnostic naming the file: an axis that is not a
boolean; `default = true` on a non-selectable agent (a non-selectable default is
reachable only as the session start, which is a contradiction the user cannot
observe); two agents declaring `default`.

**Surfaces.** The Ctrl+A cycle and the picker must include user agents. The
`/agents` browse must show each agent's axes and its source. A user agent with
`selectable = true` must be switchable in the same turn it is loaded, without a
restart if the existing asset-refresh path already reloads agents — verify which
it is and record the answer rather than assuming.

**Docs.** Document the three fields with one example document each for: a
switchable-only agent, a spawnable-only agent, and both.

## 7. Ordered work packages

**W1 — read before build.** Determine whether agent documents hot-reload through
the asset-refresh path or require a restart, and whether the TUI's local vector is
rebuilt on refresh. Record the answer. If refresh does not rebuild the TUI vector,
that is a finding for this milestone, not a separate plan.

**W2 — axis override in `extends`.** Implement and test declared-axis-wins.

**W3 — validation and diagnostics.** The three rejections in §6, each with a
test.

**W4 — surface parity.** Cycle, picker, browse columns, and the inline-load
behaviour from W1.

**W5 — documentation and example.**

## 8. Failure, cancellation, restart, contention semantics

- An invalid document yields a diagnostic and an excluded agent; it does not
  abort loading of the other agents.
- Two documents declaring the same agent name: existing duplicate handling applies;
  the axes must not introduce a second resolution order.
- Restart: axes are re-derived from files. A user agent that was selected and then
  removed must fall back to the declared default, not to index zero of a stale
  vector.

## 9. Compatibility and migration

Purely additive. No existing document needs to change; a document declaring only
`mode` keeps working through M001's projection.

## 10. Required tests

- A project document declaring `selectable = true` appears in the cycle and the
  picker.
- An `extends` overlay flipping one axis keeps the other from its base.
- A non-boolean axis is rejected with a diagnostic naming the file.
- `default = true` on a non-selectable agent is rejected.
- Removing the selected user agent falls back to the declared default.
- An agent with `selectable = false` and `subagent = true` is spawnable and
  absent from the cycle.

## 11. Required verification commands

```bash
cargo test -p codegg --lib agent::file_agents
cargo test -p codegg --lib agent::registry
cargo test -p codegg-tui
python3 scripts/check_agent_roster_consistency.py
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
```

## 12. Documentation updates

- The agent-configuration documentation: the three fields, the `extends`
  override rule, and the fail-closed diagnostics.
- `codegg.example.jsonc` — one commented example.

## 13. Acceptance criteria

1. A user can create an agent file and switch to it with Ctrl+A.
2. A user can mark an agent spawnable without making it switchable, and the model
   can then spawn it.
3. An invalid document produces a diagnostic and cannot be selected or spawned.
4. No Rust edit or regeneration is needed for either.

## 14. Stop conditions

- If agent documents cannot be reloaded without a restart and the asset-refresh
  path is the wrong owner for that, stop and report rather than adding a second
  reload mechanism.
- If `extends` cannot express an axis override without changing its merge
  semantics for permissions, stop: that is a different decision.
- If a user agent needs to be visible to the daemon but the daemon caches the
  roster at startup, report the cache's owner instead of adding an invalidation
  path.

## 15. Closure evidence required

- A test transcript for each §10 case.
- The W1 answer, recorded.
- `verify.sh quick` output, labelled local.

## 16. Handoff notes

- M001 must be closed. Do not re-derive the axes here.
- The registry's `source_stack` is the natural place to answer "where did this
  axis come from"; prefer it to a new diagnostic field.
- Keep the example minimal: three documents, not a taxonomy.
