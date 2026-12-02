# Command Surface and Dialog Management M004 — `/agents` manages agents and subagents

Status: closed — landed 2026-12-02; closure record
`plans/closure/command-surface-and-dialog-management-corrective/004-agents-management-surface-status.md`.
ADR-0078 **accepted** 2026-12-02 (the owner answered "Accept both" to the
ADR-0078 / ADR-0079 gate, so WP0 is discharged). **D5 is decided**: the owner
answered on 2026-12-01 that `/agents` manages and does not select, so no part of
this milestone adds selection and §6 removes the selector. §17 records the three
deviations the landing produced.
Repository baseline: `0dd6274e0` (2026-12-01)

Source roadmap: `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` §7 M004

Long-term requirements:

- `plans/000-long-term-specification.md` §4.2 (Explicit ownership), §4.6
  (Progressive disclosure).
- `plans/001-terminology-and-domain-model.md` §7 (Agent terms).

Applicable ADRs:

- `plans/adrs/ADR-0078-agent-identity-across-scope-override-and-disable.md`
  (**accepted** 2026-12-02).
- `plans/adrs/ADR-0068-agent-roster-axes-are-declared-and-enforced.md` (accepted;
  consumed, not changed).

Primary class: **capability**.

## 1. Objective

Bare `/agents` opens the place where agents and subagents are **managed** —
edited, added, scoped, disabled, restored and deleted — and no longer the place
where the active agent is **selected**.

## 2. Why this milestone is ready

Most of the capability already exists and only needs to be reached and completed:

- The Agents side panel lists `registry.list()` and already offers edit, add,
  delete-with-confirmation, deactivate and restore
  (`crates/codegg-tui/src/panels/agents.rs:240-329`), opened by `/panels` → Agents
  (`crates/codegg-tui/src/commands/panels.rs:558-567`).
- Editing is already a real text editor over the shared `document.v1` controller,
  not a form (`crates/codegg-tui/src/commands/agent_editor.rs:1-7`), and it already
  writes through the checked document path for both the workspace and the global
  root (`src/core/global_agent_authority.rs:1-45`).
- Subagents are already in `registry.list()`; only the selection dialog filters
  them out (`crates/codegg-tui/src/app/modal.rs:342-350`).
- Agent switching does not depend on the box: `Ctrl+A` is `SwitchAgent`
  (`crates/codegg-tui/src/input.rs:14`, `:966`) and is asserted in both the Insert
  and Normal maps (`:2536-2559`).

The two gaps that block the milestone are exactly the two ADR-0078 answers: a
disabled default disappears from resolution (`src/agent/registry.rs:381-393`), and
there is no scope vocabulary beyond global/workspace
(`AgentSourceKind`, `src/agent/registry.rs:527-535`; `DocumentScope`,
`crates/codegg-protocol/src/document.rs:41-49`).

## 3. Current implementation evidence

- **Bare `/agents` opens the selector.** `commands/agents.rs:850-854`; the dialog's
  rows are the selectable agents with a current-agent check (`app/modal.rs:342-350`,
  `components/dialogs/agent.rs:183-207`), and `Enter` emits `SelectAgent`
  (`components/dialogs/agent.rs:249-281`, `app/input.rs:119-129`). `/agent` opens
  the same dialog, which is why the catalogue has two identities for one surface
  (`command_catalog.rs:968`, `:1022`) — retired by M003.
- **The selector's whole chain is one dialog wide.** `TuiMsg::SelectAgent`
  (`app/types.rs:199`) is handled at `app/input.rs:119` and dispatched at
  `app/mod.rs:5767`, and the dialog at `components/dialogs/agent.rs:272` is the
  variant's **only** producer. Its frontend action
  (`FrontendAction::SelectAgent`, `crates/codegg-core/src/frontend_action.rs:78`,
  slug `select_agent` at `:144`, listed at `:206`, asserted at `:468`) therefore
  loses its producer at the same moment.
- **The management panel's keys are not the requested ones.** It uses `n` new, `t`
  deactivate, `d` then `d` delete, `r` restore, `e`/`Enter` edit
  (`panels/agents.rs:240-329`). The owner asked for `a`, `e`, `d`, `r`, `s`.
- **Delete already distinguishes a default.** `agent_editor.rs:125-157` refuses to
  delete a default origin; `:421-447` opens an existing override for editing
  rather than toggling it.
- **A disabled default is gone.** `disable = true` is an `OverlayFlags` field
  (`src/agent/file_agents.rs:274-283`; markdown files cannot carry it, `:204`), and
  the resolver removes the name and keeps only an `Info` diagnostic
  (`src/agent/registry.rs:381-393`).
- **The new-agent template is thin.** `agent_editor.rs:88-109` carries `name`,
  `description`, `mode` and commented examples only; it does not expose the
  authority axes (`selectable`, `subagent`, `hidden`, `default` —
  `src/agent/definition.rs:88-128`, `:140-162`), permissions, capability, model or
  tools.
- **Scope is two roots, and the third is not representable.** Global is
  `<config>/codegg/agents/`, project is `<workspace>/.codegg/agents/`
  (`src/agent/registry.rs:727-805`). Creating defaults to project; `:new global`
  selects global (`agent_editor.rs:383-409`).
- **Resolver precedence is built-ins, global, project, config `agent`, config
  `mode`** (`src/agent/registry.rs:739-805`; `architecture/agent.md` §agent
  resolution).

## 4. Invariants that must not regress

- **I1 management is not selection.** Opening `/agents` must not change the active
  agent, and no key inside it selects one.
- **I2 a default is never destroyed.** Editing creates an override; deleting a
  default disables it; restore removes only the override.
- **I3 one editor.** All editing goes through the existing `document.v1` path. A
  second editor, a form-based editor, or a direct `fs::write` is a defect.
- **I4 the roster axes keep their authority.** `hidden` stays presentation-only;
  `selectable` and `subagent` keep deciding who may pick and who may spawn
  (ADR-0068).
- **I5 a disabled agent is unselectable everywhere**, not only in this panel.

## 5. Scope

**In:** the bare `/agents` routing, the Agents panel's rows and keys, the
new-agent template, the scope question and the scope move, the disabled/restore
representation, subagent labelling, and the `DocumentScope::ProjectAgent` root
when ADR-0078 is accepted.

**Out:** the roster axes; the agent picker used by `task` and by `--agent`; the
permission model; plugin-contributed agents; the text forms `show`, `diff`,
`validate`, `reload`, `--all` (they stay as they are).

## 6. Required production changes

**Routing**

- Bare `/agents` opens the management surface instead of `Dialog::Agent`. If the
  management surface is the existing side panel, this is a routing change and no
  second implementation; if it is a modal, it must reuse `agent_rows_for_root` and
  the same key handlers rather than restate them.
- **The selector is deleted, not hidden (D5).** Remove
  `components/dialogs/agent.rs`, `TuiMsg::SelectAgent` (`app/types.rs:199`), its
  handler (`app/input.rs:119-129`) and its dispatch arm (`app/mod.rs:5767`). With
  the dialog gone the variant has no producer, and the repo forbids
  `#[allow(dead_code)]`.
- **Classify `FrontendAction::SelectAgent` in the same commit.** It loses its only
  producer (`crates/codegg-core/src/frontend_action.rs:78`); remove it with its
  slug (`:144`) and its two references (`:206`, `:468`), or record why it stays.
  `scripts/check_frontend_action_set.py` is the guard that says whether the
  declared set and the dispatchable set still agree — run it, do not reason about it.
- Switching does not move: `Ctrl+A` stays `SwitchAgent` (`input.rs:14`, `:966`).
  No new picker replaces the dialog.

**Panel rows**

- A row carries: name, origin (built-in / global / project / workspace), the
  authority axes as badges (`subagent`, `disabled`, `default`), and the
  description.
- Disabled agents are included, from the management projection (ADR-0078 R2).

**Keys** — `a` add, `e`/`Enter` edit, `d` delete-or-disable (two-press confirm),
`r` restore, `s` scope, `j`/`k`/`g`/`G` navigate, `Esc` close. `t` retires into
`d`.

**Add**

- `a` first asks the scope (global / project / worktree), defaulting to project,
  then opens the editor on a template that exposes **every** option the schema
  accepts, each field present and commented: name, description, mode, selectable,
  subagent, hidden, default, capability, permissions, model, tools, and the role
  field a planner uses.

**Delete**

- A custom agent: confirm, then delete the file through the document controller.
- A default with no override: confirm, then write an override carrying
  `disable = true` at the scope the built-in resolves at (global).
- A disabled default: the same key removes the flag (and deletes the file when it
  existed only to carry it). No confirmation is needed to re-enable.
- An agent with an override: confirm, then delete the override, leaving the
  built-in. That is what `r` does too; the two are the same operation, and `d` on
  an overridden default must say which one it removed.

**Scope**

- `s` offers global / project / worktree, marks the current one, and moves the
  file through the checked document path: create at the target, then delete at the
  source, in that order, so a failure leaves the agent in place.
- A built-in has no scope to move; `s` says so and offers override instead.
- The worktree root is `<checkout>/.codegg/agents/`; the project root is the
  catalog project's primary checkout, an out-of-workspace write that requires
  ADR-0078 R3's named root and gate.

## 7. Ordered work packages

**WP0 — ADR-0078 accepted.** No work before it. *Discharged 2026-12-02.*

**WP1 — the projection split.** `list_selectable`, `list_spawnable`, `list_managed`;
every consumer classified; a test per consumer that a disabled agent is absent
where it must be. Acceptance: no consumer uses `list()` ambiguously.

**WP2 — routing.** Bare `/agents` opens management. Acceptance: opening it changes
no active agent; `Ctrl+A` still cycles.

**WP3 — rows and keys.** `a`/`e`/`d`/`r`/`s` with the semantics above and a footer
hint naming them. Acceptance: each key does what this plan says on a built-in, an
overridden built-in, a custom agent and a disabled default.

**WP4 — the template.** Every option present and commented. Acceptance: a
newly-created agent parses, resolves, and shows each field it declared; a test
round-trips the template through the loader.

**WP5 — scope move.** The `ProjectAgent` root, the gate, the create-then-delete
move, and the writer disposal entry. Acceptance: a move from project to worktree
leaves exactly one file; a move that fails at create leaves the source untouched;
a path escaping either root is refused.

**WP6 — badges.** Subagent, disabled, default and origin. Acceptance: a subagent
row is visibly a subagent; a disabled default is visibly disabled and actionable.

## 8. Failure, cancellation, restart, contention semantics

- A move that fails at create leaves the source in place and reports the target
  error.
- A delete that fails leaves the row and the file.
- Concurrent edits to one agent file go through the document controller's own
  save path; the panel does not cache file contents.
- A reload while the panel is open re-derives rows and keeps the selection by name.

## 9. Compatibility and migration

- An existing `disable = true` file keeps its selection/spawn meaning and gains
  visibility (ADR-0078 §6). That is a user-visible correction and must be stated,
  not discovered.
- No wire change for the axes; one `DocumentScope` variant is added, which an older
  peer refuses rather than guesses.
- The `/agents` text forms keep working.

## 10. Required tests

- A disabled default is present in management and absent from selectable and
  spawnable.
- `d` on an enabled default writes `disable = true`; `d` again removes it; the
  built-in still resolves after `r` removes an override.
- `s` moves a file between the three roots; a failed create leaves the source.
- `a` defaults to project and the created file declares every template field.
- Opening `/agents` does not change `agent_state.current_agent`, and no key inside
  it does either.
- A subagent row carries the subagent badge.
- The selector is gone: nothing constructs `TuiMsg::SelectAgent`, and
  `check_frontend_action_set.py` exits 0 over the classified action set.

## 11. Required verification commands

```bash
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_frontend_action_set.py
python3 scripts/check_writer_disposition.py
python3 scripts/check_core_boundary.sh
cargo test -p codegg --lib -- agent
cargo test -p codegg-tui --lib -- agents
cargo test -p codegg-core --lib -- document
cargo clippy -p codegg -p codegg-tui -p codegg-core --lib --tests -- -D warnings
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/agent.md`: the three roots, the precedence with the third root, the
  disable-is-state rule, and the management projection.
- `docs/tui.md`: the `/agents` keys.
- `docs/writer-disposition.toml`: the scope-move write and the project root.
- `CHANGELOG.md`: one entry.

## 13. Acceptance criteria (externally observable)

1. `/agents` lists primary agents, subagents and disabled defaults, each labelled.
2. `e` opens the agent's TOML in the editor; saving changes its behaviour.
3. `a` asks the scope, defaults to project, and opens a template that exposes every
   option.
4. `s` moves a custom agent between global, project and worktree.
5. `d` on a default disables it after confirmation; `d` on the disabled default
   re-enables it.
6. `r` restores an edited default.
7. Opening the surface changes no active agent; `Ctrl+A` still switches.

## 14. Stop conditions

- If ADR-0078 is not accepted, stop at WP0.
- If the management surface cannot reuse the existing panel's rows and handlers
  without a second key map, stop and report: two key maps is the defect this line
  exists to remove.
- If a project-root write cannot be gated without weakening workspace containment,
  stop; do not reach the project root by joining a relative path.

## 15. Closure evidence required

A live receipt showing each key on each agent kind; a disabled default visible and
re-enabled; a scope move with both files' paths before and after; the projection
tests; `verify.sh quick` exit 0.

## 16. Handoff notes

- Almost all of this exists. The work is **completion and routing**, not a second
  implementation: reuse `panels/agents.rs` and `agent_editor.rs`.
- The owner's words were *this panel should be more about managing different
  agents than selecting them*, so a side panel is a legitimate reading of *box*.
  If the owner wants a modal instead, the row model and keys still come from the
  panel.

## 17. Amendment (landed 2026-12-02)

Three things moved after this plan was written. Each is recorded here, and each
is a change of the plan rather than a claim that the plan was right.

### 17.1 `Esc` closes the question, not the panel

§6 lists the panel's keys and ends with "`Esc` close". The landing does not close
the panel on `Esc`. It closes the **scope question** - the one place the panel has
something open to close - and when the panel is unarmed `Esc` is the app's mode
switch: `InputAction::Cancel` returns `PanelKey::PassThrough` and the panel never
claims it. The panel's exit is `Shift+Q`.

The reason is ownership, and this plan lost it. `AGENTS.md` owns the key map for the
whole product: "`Esc` is the **mode switch** (Insert <-> Normal) and never returns a
panel's selection to the main LLM - `Shift+Q` is the panel exit." A plan's key table
does not get to take a key from the product rule that names both its meaning and its
owner. Two owners for one key is the defect this line exists to remove, so the
product rule wins.

The behaviour is asserted rather than assumed:
`esc_closes_the_question_and_is_the_mode_switch_otherwise`
(`crates/codegg-tui/src/panels/agents.rs`) closes the question with `Esc` and asserts
that the app's `Cancel` passes through untouched.

### 17.2 The template does not carry `capability` or `tools`

§6 says the template exposes "name, description, mode, selectable, subagent,
hidden, default, capability, permissions, model, tools, and the role field". The
landing template carries every one of those **except** `capability` and `tools`, and
the plan is what is wrong here: the loader's schema reads no `capability` key and no
`tools` key, so a template line naming them would be **silently ignored** rather than
applied - the file would parse, the agent would appear, and the two fields would do
nothing.

The template therefore says so in the file it writes:

> capability and tools are deliberately absent: this schema does not read them,
> so a line here would be silently ignored rather than applied.

Every key the schema *does* read is present and commented: the four roster axes
(`selectable`, `subagent`, `hidden`, `default`), the planner `role`, the model family
(`model`, `fallback_model`, `variant`), the sampling and step budget, the prompt
fields, and the per-tool `permissions` block. Three tests hold that line:
`the_template_declares_every_key_the_file_schema_accepts`,
`the_template_carries_every_axis_it_declares` and
`the_template_round_trips_through_the_loader`
(`crates/codegg-tui/src/commands/agent_editor.rs`).

### 17.3 The project root is often unknown, and the code refuses rather than guesses

§5 and §6 make the project scope the catalog project's **primary checkout**. The
landing resolves it through the daemon's project record, and the daemon knows a
project's primary checkout only once the session has one: the project picker
populates `project_details`, and the Workspace dashboard populates
`workspace_dashboard`. In a session where neither has happened, the resolver
**refuses**:

> the project's primary checkout is not known in this session - open the project's
> workspace view so the daemon reports it

The refusal is correct - a guessed path is an out-of-workspace write, and ADR-0078
R3 exists to stop exactly that - but it makes the project scope **unavailable in a
fresh session**, and the panel says so on the scope question instead of offering a
root it cannot prove. The scope question therefore defaults to project and marks it
unavailable when it is, which is what
`the_scope_question_defaults_to_project_and_refuses_what_is_unreachable` asserts.

The same fact has a second edge. On the collapsed profile - where the project's
primary checkout **is** this checkout - the project root and the worktree root are
one directory, so a create-then-delete move would delete the file it had just
written. The move therefore refuses "already lives at this scope" and says why
(`a_collapsed_project_root_offers_one_local_scope_and_says_why`).
