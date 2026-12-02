# ADR-0078 — An agent keeps one identity across scope, override and disable

Status: **accepted** — 2026-12-02, on the decision owner's instruction to
implement M004 and M005 of `command-surface-and-dialog-management-corrective-addendum`
in full ("Accept both", answering the ADR-0078 / ADR-0079 gate in one answer).
The instruction is the owner's acceptance; it is recorded here with that
attribution and was not self-accepted by this document's author.

Date: 2026-12-01

Decision owners: repository owner (David Bowman).

Related specification sections:

- `plans/000-long-term-specification.md` §4.2 (Explicit ownership) and §4.6
  (Progressive disclosure).
- `plans/001-terminology-and-domain-model.md` §7 (Agent terms).

Affected subsystem roadmaps:

- `plans/subsystems/agent-roster-roadmap.md` (closed 2026-11-28; ADR-0068
  declared the selectable / subagent / default axes, and is consumed here, not
  changed).
- `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md`
  (milestone M004).

## 1. Context

A shipped agent is a compiled asset (`assets/agents/*.toml` into
`src/agent/builtins/generated.rs`). A user-authored agent is a file under one of
two roots that the resolver reads after the built-ins:
`<config>/codegg/agents/` (`AgentSourceKind::GlobalFile`) and
`<workspace>/.codegg/agents/` (`AgentSourceKind::ProjectFile`) —
`src/agent/registry.rs:727-805`. Precedence is built-ins, then global, then
project, then config `agent` overrides, then config `mode` overrides.

Three properties of that arrangement are load-bearing and currently unstated:

1. **An override is a second definition of the same name.** A file whose name
   matches a built-in merges over it, and `replace = true` replaces it outright
   (`src/agent/file_agents.rs:274-283`). The pair is already presented as one
   agent with a source stack (`/agents diff <name>`).
2. **`disable = true` deletes the agent from resolution.**
   `src/agent/registry.rs:381-393` does `resolved.remove(&name)` and leaves only
   an `Info` diagnostic. The name then appears in no list, cannot be selected,
   cannot be spawned, and — the point of this record — cannot be re-enabled from
   any surface, because the surface enumerates resolved agents.
3. **There is no scope vocabulary.** `AgentSourceKind` names
   `Builtin / GlobalFile / ProjectFile / ConfigAgent / ConfigMode / Session /
   PluginFile` (`src/agent/registry.rs:527-535`). A management surface that
   offers *global / project / worktree* has to map those three words onto file
   locations, and the mapping is not obvious: when a session runs in a managed
   worktree, `<workspace>/.codegg/agents/` **is** worktree-scoped already, and
   there is no root that means the project's primary checkout.

## 2. Decision drivers

- A management panel must be able to show, and act on, an agent it can no longer
  resolve. A disabled default that disappears cannot be restored by the only
  surface the owner asked for.
- A shipped default must stay editable without editing a compiled asset, and
  must stay recoverable after editing.
- Writing a project-scoped agent from a worktree session writes outside that
  session's workspace root, which is exactly the class of write the workspace
  containment rule exists to refuse (`src/core/global_agent_authority.rs:1-45`
  established the second named root for the global case).
- The repository already has one narrow, checked authority for an out-of-
  workspace agent root. A third root should be the same shape, not a new
  mechanism.

## 3. Considered options

### Option A — keep the resolver as the authority; make disable state it retains

An agent is one identity named by `name`. Sources form a stack under that name.
A disabled agent stays in the resolved set with `disabled = true`; the
selectable and spawnable projections filter it out, `list()` does not. Scope is
the directory the file lives in, and the three scopes are three named roots:
global, project (the catalog's primary checkout), workspace (this checkout,
which is the worktree when the session runs in one). Defaults are always global
and are never scoped; they are only overridden or disabled.

Benefits: no second store; the existing overlay flag carries the state; the
panel can list a disabled default and re-enable it; `diff` already shows the
stack, so an override is legible.

Costs: resolution stops dropping entries, so every consumer that assumed
`list()` is the enabled set must be audited. The panel and the pickers must read
two projections instead of one.

Failure mode: a consumer that should filter `disabled` does not, and a disabled
agent remains spawnable. Detectable by a test per projection.

### Option B — a disabled-names sidecar per scope

A separate list of disabled names, consulted at projection time, with the file
left untouched.

Benefits: resolution is unchanged, so nothing that consumes it moves.

Costs: a second source of truth beside `disable = true`, which already exists
and already has a schema; the two can disagree; the sidecar needs its own
scope, revision and migration.

Failure mode: the flag and the list conflict, and which wins is undefined.

### Option C — make the built-in assets editable in place

Ship the built-in TOMLs as files on disk in a managed directory and let edits
target them.

Benefits: one editing path for every agent.

Costs: an upgrade overwrites user edits, or has to merge them; the compiled
asset remains the fallback for a missing directory, so two sources survive
anyway; `scripts/generate_builtin_agents.py` owns the generated module, so the
on-disk copy would be a third representation.

Failure mode: an upgrade silently reverts a customised default with no record.

## 4. Decision

**Option A.** Three rules, stated so that a surface can be written against them:

**R1 — identity is the name, across the stack.** A built-in and every file that
names it are one agent. Editing a built-in materialises an override file at the
chosen scope; the built-in remains the fallback beneath it. `r` (restore) is
offered exactly when the stack has more than the built-in, and it removes the
override.

**R2 — disable is state, and resolution retains it.** `disable = true` stops
meaning *remove*. The resolved agent carries `disabled = true` and the
diagnostic stays. The **selectable** and **spawnable** projections exclude it;
the **management** projection includes it. Deleting a default is therefore
disable, and pressing the delete key on a disabled default re-enables it by
removing the flag (and deleting the file when the file existed only to disable).

**R3 — scope is the file root, and a default's scope is global.** A user agent
lives at exactly one of three roots: global, project, or workspace. Moving an
agent between scopes is a move of that file between those roots through the same
checked document path, never a second record. The project root is
**out-of-workspace** when the session runs in a managed checkout, so it is a
named root with its own gate, in the shape `global_agent_authority.rs` already
established — a `DocumentScope::ProjectAgent` arm, a bare `<name>.toml` filename
rule, and the shared checked create/write/delete beneath it. A built-in has no
scope to change: it is global by construction, and the management surface offers
it override and disable, not scope.

## 5. Consequences

Positive:

- The management panel can be written against one enumeration, with the disabled
  set visible and actionable.
- No new store, no new schema, no migration for the disable state.
- The third root reuses an accepted pattern rather than inventing one.

Negative:

- `AgentRegistry::list()` changes meaning for every consumer. Each consumer must
  be classified as selectable / spawnable / management, and a consumer left
  unclassified will keep a disabled agent reachable.
- The project root is a new write destination, and its gate is new code on an
  authority path.

Neutral:

- `AgentSourceKind` keeps its variants; a disabled agent keeps the source kind it
  was disabled at, which is what makes the message *disabled by global file
  overlay* possible.

## 6. Compatibility and migration

- An existing `disable = true` file keeps its meaning for selection and spawning
  and gains visibility in the management projection. No file rewrite.
- A user who disabled a default before this decision sees it again, marked
  disabled. That is the intended correction, and it must be stated in the
  milestone record rather than treated as a regression.
- No wire change: the roster axes are already carried on the agent projection.
- `DocumentScope` gains one variant. A peer that does not know it refuses it
  rather than guessing, which is the existing behaviour for an unknown scope.

## 7. Security and reliability implications

- The project root is a write outside the workspace. It must be gated, named and
  audited exactly as the global root is; it must not be reached by joining `..`
  onto the workspace root.
- Re-enabling by deleting the file must delete only a file that the tool wrote
  for that purpose; a file carrying other content is edited, not deleted.
- A disabled default must remain unselectable in every frontend, including the
  daemon's session selection, headless `--agent`, ACP and the `task` tool's
  agent parameter. One projection per consumer, one test each.

## 8. Verification

- A resolved disabled default is present in the management projection and absent
  from the selectable and spawnable projections.
- Pressing delete on an enabled default creates or edits an override carrying
  `disable = true`; pressing it again removes exactly that flag.
- Restore is offered only when an override exists, and removes it.
- A project-scoped write from a worktree session lands in the project root and
  nowhere in the workspace; a path that escapes either root is refused.

## 9. Supersession

None. This record consumes ADR-0068 (the roster axes) and does not amend it.
