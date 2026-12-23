# ADR-0086 — Project agent trust is a durable per-directory grant with allow-only inheritance

Status: **accepted** — 2026-12-10, on the repository owner's instruction in the session-independent-surface work order ("accept any ADRs and promote plans from proposed") and the owner's answer "launch directory, but for when allowed, all new worktrees inherit allowed state" to the design question this ADR decides. The instruction is the owner's acceptance, recorded here with that attribution; it was not self-accepted by this document's author.

Date: 2026-12-10

Decision owners: repository owner (David Bowman), answered 2026-12-10: "launch directory, but for
when allowed, all new worktrees inherit allowed state. new worktree for allowed launch directory
does not need approval."

Related specification sections:

- `plans/001-terminology-and-domain-model.md` — project identity; "workspace" retired as user-facing
  vocabulary.
- `plans/000-long-term-specification.md` — project catalog and the agent permission boundary.
- `plans/002-long-term-roadmap.md` — project catalog.

Affected subsystem roadmaps:

- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` — the line that carries the work.
- `plans/subsystems/project-catalog-roadmap.md` — closed at `plans/closure/project-catalog/004-status.md`;
  the catalog already registers a project on a miss. This ADR adds a grant to the project, and does
  not reopen a closed milestone.
- `plans/adrs/ADR-0085-actions-bind-a-session-on-demand.md` — the seam this grant gates.

## 1. Context

A launch directory already resolves to a project: `App::bootstrap_launch_project_context` sends
`WorkspaceRegister` then `ProjectRegister`, and the core handlers create on a miss
(`WorkspaceRegistry::get_or_register`, `ProjectCatalog::register_local_project`). The comments in
`crates/codegg-cli/src/main.rs` and on `bootstrap_launch_project_context` that describe registration
as "lookup only" contradict the handlers and are wrong.

What does not exist is any notion of whether an **agent** may run there. `ProjectCatalogRecord` has
no trust or permission field, the launch registration supplies none, and no dialog asks. A project
created by pointing codegg at any directory is therefore immediately usable for agent runs.

The owner's requirement is the inverse of a lockout: a project must always exist so that nothing is
gated on its absence, and the only thing an unanswered or refused prompt may withhold is the agent
itself. Terminal, editor, files, sessions list, goals, tasks and every panel keep working.

## 2. Decision drivers

- A never-seen directory must be usable as a workspace the moment codegg opens in it.
- Running an agent model in an untrusted tree is the risk; reading, editing and a shell are not.
- The answer must be durable, revisitable, and visibly "previously blocked" on the next launch.
- Worktrees are the common case in this repository; re-approving every checkout is friction the
  owner explicitly excluded.
- The decision must be readable with no session bound, because it gates session creation itself.

## 3. Considered options

**A. A durable grant keyed by canonical directory, with allow-only inheritance across one
repository family (chosen).** Each directory has `unanswered | allowed | denied`. A directory that
is new to the catalog inherits `allowed` when it belongs to the same repository family as an allowed
directory (resolved through the common git directory, never by path prefix). `denied` is never
inherited. Benefits: one explicit decision per tree the user actually opens; worktrees do not
re-prompt; a blocked directory cannot be trusted by accident. Costs: a second identity (repository
family) beside the directory key.

**B. Trust keyed by project identity only.** Simpler key. Costs: a project's worktrees share one row,
so blocking a scratch checkout would block the main tree, and a new clone of the same repository
outside the catalog would ask again with no rule to explain it.

**C. Trust keyed by the whole repository.** One answer covers every checkout. Costs: trusting one
directory silently trusts paths the user never saw, which the owner's answer rejects.

**D. No durable grant: ask every launch.** Costs: the box reappears forever, and the owner asked for
re-asking only while a directory is blocked.

## 4. Decision

1. **Three states, durable.** `ProjectCatalogRecord` (or an adjacent grant row keyed by project and
   canonical directory) carries `agent_trust`: `unanswered`, `allowed`, `denied`. A project created
   for an unseen directory is created with `unanswered` — never silently `allowed`.
2. **The prompt asks once, at launch, and blocks only agents.** When the launch directory's trust is
   `unanswered`, a box appears over the normally loaded surface asking whether agents may run
   there. Choosing **no** records `denied` and leaves every non-agent surface working. Choosing
   **yes** records `allowed`.
3. **A denied directory re-asks on the next launch,** stating that it was previously blocked, so the
   answer can be changed. An allowed directory does not ask.
4. **Allow-only inheritance.** A directory whose trust is `unanswered` inherits `allowed` when its
   repository family contains an `allowed` directory. The family is resolved from the common git
   directory of the checkout, not from a path prefix, so a sibling directory that merely shares a
   parent is not trusted. `denied` never inherits, and a directory inside a `denied` family asks.
5. **The grant gates agent run start, and nothing else.** The enforcement point is the on-demand
   session seam (ADR-0085) plus subagent spawn, schedules that start an agent, and any resumed agent
   turn. Terminal, editor, files, panels, the session list and reads are never gated.
6. **Project vocabulary.** User-facing copy says "project". Durable and wire identifiers keep
   `workspace`; the rename is copy, not schema.

## 5. Consequences

Positive: an unseen directory is immediately a project with a working terminal and editor; the only
prompt is about agents; worktrees stop re-asking once the tree is allowed; a blocked tree stays
blocked until the user says otherwise.

Negative: two keys (directory and repository family) must agree about what a family is, and a
mistake there either over-trusts a sibling or re-prompts a worktree. The family resolution is
therefore required to use git's common dir and to be tested against the detached-worktree layout
this repository itself uses.

Neutral: an `unanswered` directory that inherits `allowed` never writes a grant of its own; it
resolves to the family's grant. A later denial of the family's allowed directory must not retroactively
deny a directory that already ran.

## 6. Compatibility and migration

Additive storage only: a nullable grant with `unanswered` as the absent value, so no backfill is
needed and every existing project keeps working. Existing projects have no grant and are treated as
`unanswered`, which means the owner will see one prompt per existing directory on the next launch —
the intended behaviour, not a regression.

## 7. Security and reliability implications

`unanswered` must behave as `denied` for agent start: an unanswered directory cannot run an agent
before the user answers. Inheritance must fail closed — if the repository family cannot be resolved,
the directory asks rather than inherits. The grant is read before a session is created for an agent,
so a denied project has no path to a session through direct prompt, subagent, schedule or resume.

## 8. Verification

- Unit tests: unseen directory → `unanswered` and no agent session; deny → no agent session and every
  other surface works; allow → agent session; relaunch while denied → box with "previously blocked";
  new worktree of an allowed family → inherits, no box; sibling directory outside the family → asks;
  denied never inherits.
- A live `tui-test` receipt in a never-seen directory: terminal painted and usable while the prompt
  is unanswered, then a prompt refused for trust and not for a session.

## 9. Supersession

Supersedes nothing. Adds the grant the closed project-catalog line did not include.

## Source verification

Verified 2026-12-10 against `f930830ae`: `ProjectCatalog::register_local_project` inserts into
`logical_project` on a miss; `ProjectCatalogRecord` carries no trust field; no trust dialog exists in
the traced launch path; the contradictory "lookup only" comments were read in `main.rs` and
`app/mod.rs`.
