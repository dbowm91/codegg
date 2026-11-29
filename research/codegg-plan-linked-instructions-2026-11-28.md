# Plan-linked instructions and delegated checklists

Research record — 2026-11-28
Repository baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538`
Scope: research and design only. No production code was changed, and no build, test or verification
command was run for this record.

> **Revised in part (2026-11-28).** The child-checklist mechanism at §6's delegation design (the
> parent that seeds, adds, removes and alters its direct children's items) is the option that was
> **considered and not taken**. `research/codegg-planning-backend-reconciliation-2026-11-28.md`
> keeps subagents out of the planning tools, carries delegation on the existing workstream claim
> store instead, and retires `subagent_todo_access` rather than reserving it — so §8's item 4
> ("reversing the subagent stance") no longer describes the direction. The corpus, address and
> context-economics findings below stand. Git is also not a requirement: what auditability needs is
> a history medium that retains prior content. The ADR that resulted is
> `plans/adrs/ADR-0074-planning-corpus-authority-and-delegated-assignment.md` (**proposed**), and
> the plans are P001 and P002 of
> `plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md`.

## 1. The question

Today a checklist item is one line. The ask is to let it carry, or rather **reach**, more: specific
instructions that stay reliable across compactions, backed by a planning corpus of Markdown files
that mirrors how this repository plans its own work (ADRs, registry, subsystems, implementation
plans, closures), with items optionally linked to sections of those files. Related asks:

- the model can always consult the planning system to see where it is;
- the user can easily inspect it;
- a hybrid: the canonical text stays in Markdown under Git so diffs are auditable, and a linked item
  is a *pointer* the harness resolves, not a copy;
- subagents get isolated checklists that survive their own compactions, while a parent can seed,
  add, remove and alter its children's items;
- a child can read planning documents but cannot alter them; its status signalling goes through the
  todo tool, so the corpus diff stays auditable;
- all of it optional: no link required, no child checklist required.

This record answers four things: what the harness already has, what the context cost of each option
is, what other harnesses do that we can copy or avoid, and what the resulting design and its
open decisions are.

## 2. Executive summary

1. **Do not put instruction text in a checklist item.** Add an optional *address* to a planning
   document section, resolved on demand. A pointer costs roughly 25-35 tokens; a section body costs
   roughly 400-800. Resident instruction bodies are the one design that fails the context test.
2. **The harness already contains most of the machinery, in three places.** A goal can already carry
   a `plan_path` whose whole file is read and digested; `WorkPlan` already carries per-item
   descriptions, acceptance criteria, evidence, dependencies and revision-checked updates; and an
   external-plan binding already implements the "repository is canonical, CodeGG keeps a mirror,
   digests reconcile" authority model for Eggplan. The design should extend those three, not build a
   fourth planning subsystem.
3. **The gap is linking, not capacity.** `WorkItem` already allows a 1024-character description and
   up to 16 acceptance criteria of 512 characters each. "More than a line" is *already possible* at
   the durable layer. What is missing is (a) a stable address into a Markdown corpus, (b) resolution
   with a per-section digest, (c) availability to subagents, and (d) a cache-stable placement in the
   prompt.
4. **The single largest efficiency defect is that the checklist block is injected as
   `CacheClass::Volatile`, and that the existing plan-file digest is whole-file.** A volatile block
   cannot ride the cached prefix; a whole-file digest reports "changed" when a different section
   changed. Both are fixable without new storage.
5. **Other harnesses converged on three things we should copy**: a bounded, non-echoing write
   (Codex tells the model explicitly not to repeat the plan after updating it; Gemini CLI's item is
   only description plus status and its UI owns the full view); **traceability by address** (Kiro
   tasks end with `_Requirements: 1.1, 2.3_` addresses; spec-kit tasks carry `[US1]` plus a file
   path); and **progressive disclosure** as the answer to context cost (Claude Code). We should also
   copy Claude Code's *reversal*: it replaced its TodoWrite tool with a task tool because injected
   reminders made the model over-adhere to the list and because subagents needed to coordinate on a
   shared one.
6. **This line needs an ADR before a plan.** It grants a read root outside the workspace, reverses a
   deliberate "subagents must never have access to in-flight planning tools" stance, and fixes an
   authority model for a corpus that agents can write. Those are decision-level, not
   implementation-level.
7. **One correction to the M001 draft already in this repository.** That plan proposed removing
   `subagent_todo_access` as a dead configuration key. It is not dead: it is the intended switch for
   delegated checklists and this research gives it a reader. Only `update_frequency` is genuinely
   redundant. The M001 plan is amended accordingly.

## 3. What the harness already has

Stated at symbol level so the record does not rot when a line moves.

| Capability | Where | What it does today | What it lacks for this ask |
|---|---|---|---|
| Goal-bound plan file | `Goal.plan_path`, read in `src/agent/context_runtime.rs` | reads the **whole** file when it lives under the workspace root; otherwise records `plan_unavailable`; computes `plan_digest` over the whole content | section addressing, per-section digest, on-demand retrieval, a corpus root outside the workspace |
| Plan mode | `plan_enter` / `plan_exit` in `src/tool/plan.rs` | hides mutating tools, keeps read-only inspection plus the todo tools, and `plan_exit` optionally takes a `plan_file` which it reads into the build context | any notion of a managed corpus or of linking items to it |
| Durable work plan | `WorkPlan` / `WorkItem` in `crates/codegg-core/src/work_plan/` | item descriptions up to 1024 chars, up to 16 acceptance criteria of 512 chars each, evidence references, dependencies, parent items, blocker and next-action, revision-checked item updates, a bounded projection | any reference to an external document; it is session-scoped |
| External plan binding | `RepositoryPlanBinding` and `RepositoryItemBinding`, `src/work_plan_repository_binding.rs` | external repository is canonical for intent and lifecycle; CodeGG keeps a durable mirror; intent and projection digests; a stable per-item id map; repository-first compare-and-swap with forward reconciliation after a crash; a single-owner guard script | the bound repository is an Eggplan file-backed store, not a Git Markdown corpus; the binding is not exposed to the checklist |
| Context block model | `src/context/block.rs` | block kinds including `ProjectInstructions`, `GoalContext`, `ActiveWorkingSet`; cache tiers `StablePrefix`, `SlowChanging`, `Volatile`, `NeverCache`; lossiness `Lossless`, `ProjectedRecoverable`, `SummaryOnly` | the checklist block is `Volatile` and there is no "corpus spine" block |
| Checklist | `TodoState`, the `todo` table, `todowrite` / `todoread` | bounded in-turn list with status, priority and blocker | no address, no section resolution, no delegation |
| Subagent isolation | `src/agent/worker.rs` | three independent denials: a hard-deny list, a blocked-tool list that also blocks `plan_enter`, and a disabled task-state policy for the child | this is the stance to reverse, deliberately |
| Skills | `src/skills/` | portable `SKILL.md` packages discovered from roots and loaded on demand | a working precedent for "instructions in files, fetched when relevant", but not addressable from a checklist item |

Two observations matter more than the table.

**The corpus idea already exists at the goal level, and it is whole-file.** `plan_path` is read
wholesale into the continuation snapshot and digested as one blob. That is the right *instinct* with
the wrong *granularity*: an edit to any section invalidates the digest for every item, and the entire
document is paid for on every snapshot rather than the one section a step needs.

**The authority model already exists, and it is exactly the one this ask needs.** The Eggplan binding
documents it explicitly: the external repository is canonical for intent, item lifecycle, evidence and
closure; CodeGG keeps a durable mirror for the scheduler, agent, todo and goal surfaces; CodeGG owns
session, project and workspace identity and the execution surfaces; cross-store consistency is not one
transaction, so the repository commits first and the mirror reconciles forward. Replace "Eggplan" with
"a Git Markdown corpus" and the model transfers unchanged — including the digests and the stable
per-item id map.

## 4. Context economics

This is the part that decides the design. Four distinct costs, routinely conflated:

| Cost | What drives it | Bound today | Bound after the design |
|---|---|---|---|
| **Creation** | what the model must emit to record a step | one line per item, full list restated on every write | one line plus an optional 25-35 token address, incremental writes |
| **Resident** | what sits in the prompt each turn | the list window, injected as `Volatile` | unchanged size, moved to a cache-stable block; **no instruction bodies** |
| **Retrieval** | fetching an instruction body when needed | whole plan file, whenever a goal plan exists | one section, on demand, paged by the ordinary read tool |
| **Invalidation** | how often the stable prefix is broken | whole-file digest; volatile block | per-section digest; the spine changes only when intent changes |

### 4.1 Estimates

Estimates, not measurements; the assumptions are stated so a later measurement can replace them.

- One checklist line, with status and priority: 8-20 tokens.
- One address (document path plus anchor plus section title): 25-35 tokens.
- One mid-size plan section, 35-50 lines: 400-700 tokens.
- The current 12-item window: 150-250 tokens per turn.
- A 512-item list restated in full: roughly 6-8 thousand tokens, which is why an incremental write
  and a bounded echo are preconditions for a raised bound rather than polish.

Twenty linked items, resident, with bodies inlined: 20 x 500 = **10,000 tokens per turn**. The same
twenty items as addresses: **about 600 tokens per turn**, plus **about 10,000 tokens once** if every
body is actually read. Over forty turns the difference is roughly 400,000 versus 34,000 tokens, and
the address block is largely cacheable while a body block is not. The ratio is the argument.

### 4.2 The two defects worth fixing regardless

**The checklist block is volatile.** The block builder constructs `todo:{session_id}` and a test
pins its tier to `CacheClass::Volatile` with priority 40. A volatile block is placed after the
cacheable prefix, so every token in it is re-sent at full price on every request. For a twelve-line
list that is cheap. For a long-horizon spine that must stay stable across compactions it is the wrong
tier by construction: the spine changes only when intent changes, which is `SlowChanging` by
definition.

The fix is a split, not a reclassification:

- `plan:spine` — the corpus manifest, pinned standing instructions, and the item window, as
  `SlowChanging`, byte-identical whenever nothing changed;
- `todo:volatile` — nothing, or only genuinely per-turn state, if it is still needed at all.

**The digest is whole-file.** `plan_digest` hashes the entire document. Every linked item then
appears stale whenever any part of the file changes, which trains both the model and the user to
ignore the staleness flag. A section digest is both cheaper to compute and *more* informative: it
distinguishes "the instruction you were given changed" from "a different part of the document changed".

### 4.3 The rule that follows

> A checklist item never owns instruction text. It owns an address, a section digest, and a status.

Instruction text has exactly one owner: the corpus file. State has exactly one owner: the durable
store. Blurring those two is what produces either a plan that is really a log, or a log that pretends
to be a plan.

## 5. Precedent survey

Each entry states what the system does, what is worth taking, and what is worth refusing. Sources are
listed in §10 with what was actually opened versus read from a search result.

### 5.1 Claude Code — the reversal worth studying

A 2026 post by the Claude Code team describes replacing the `TodoWrite` tool with a **Task tool**.
Two reasons are given: reminders of the todo list made the model "think that it had to stick to the
list instead of modifying it when it realized it needed to change course"; and subagents got much
better, raising the question of how they "could coordinate on a shared todo list". Tasks, in their
description, "could include dependencies, share updates across subagents and the model could alter and
delete them". The same post describes Agent Skills as the formalisation of **progressive disclosure**:
the agent reads skill files, and those files can reference other files it reads recursively.

- **Take:** a shared, dependency-bearing task list across delegation is not an exotic feature; a
  leading harness moved its whole planning surface in that direction. Progressive disclosure is the
  established answer to context cost, and it is the same shape as "link, then read the section".
- **Take, as a warning:** over-adherence is a real failure mode of an injected list. Our injection
  text must invite revision ("change the list when the plan changes"), not just compliance. This is a
  prompt-contract requirement, not a nicety.
- **Refuse:** a shared list is not the same as an unowned one. Their tasks are a coordination surface;
  ours would sit on a durable plan, a corpus and an audit trail, and it should keep write authority
  explicit rather than emergent.

### 5.2 OpenAI Codex — the no-echo rule

Codex's model prompt documents an `update_plan` tool that "tracks steps and progress and renders
them to the user", instructs the model to "not repeat the full contents of the plan after an
`update_plan` call — the harness already displays it", and asks for an `explanation` of the
rationale when the plan changes. `AGENTS.md` is the instruction-file convention.

- **Take:** the harness owns display, so the tool result must not restate the list. This is the
  bounded-echo design, already shipped by a comparable harness, and it is what makes a large list
  affordable.
- **Take:** an explicit rationale field on a plan change. It is cheap and it makes a reversal legible
  to the user instead of silent.
- **Refuse:** nothing here. It is the closest match to the proposed write shape.

### 5.3 Gemini CLI — the minimal item

`write_todos` takes a `todos` array whose objects carry only `description` and `status`
(`pending`, `in_progress`, `completed`, `cancelled`, `blocked`). Users toggle the full list
view with `Ctrl+T`.

- **Take:** five statuses and no priority is sufficient for a shipped harness. Our richer item is a
  superset, which is fine, but it is evidence that priority is not load-bearing.
- **Take:** the full view belongs to the UI, not to the model's context.
- **Refuse:** description-only items are exactly what this research is trying to extend, so this is a
  floor rather than a target.

### 5.4 OpenCode — the lineage and the tool gate

OpenCode exposes `todowrite` and `todoread`, and `plan_enter` / `plan_exit` behind an
experimental plan-mode flag; tools are configurable globally and per agent. CodeGG's tool names and
plan-mode pair clearly descend from here.

- **Take:** per-agent tool configuration is already the natural place to express "a child may use its
  own checklist but not the plan writer". We do not need a new mechanism for that half of the ask.
- **Refuse:** an experimental flag as the resting place for a long-horizon contract.

### 5.5 Cursor — the plan as a file users can open

Cursor's Plan Mode writes a real Markdown plan before coding; plans are saved in the home directory by
default and a "Save to workspace" action moves one into `.cursor/plans` inside the project.
This is from a third-party summary, not Cursor's own documentation.

- **Take:** a plan that is a file the user can read and edit is accepted UX, and the default location
  being outside the repository is not a deal-breaker for users.
- **Take:** the workspace copy is opt-in. That maps onto a corpus that is project-scoped and outside
  the checkout, with an explicit export if a user wants it in-tree.
- **Refuse:** plans in a home directory with no identity, no digest and no version control. The ask is
  specifically an auditable corpus; a loose file is the problem, not the solution.

### 5.6 GitHub spec-kit — the strict task line

The `/tasks` command generates a dependency-ordered `tasks.md` from `plan.md` and `spec.md`. The
format is validated: a checkbox, a sequential id, optional `[P]` for parallelisable work, optional
`[US1]` mapping to a user story in the spec, and a file path. Real examples from the template:
`- [ ] T012 [P] [US1] Create User model in src/models/user.py` and
`- [ ] T005 [P] Implement authentication middleware in src/middleware/auth.py`. Tasks are grouped
into phases by user story, with Setup, Foundational and Polish phases around them.

- **Take:** a task line carries **two independent addresses** — a story identifier and a file path —
  and both are cheap. It is the closest shipped precedent for "a task that points at its
  specification".
- **Take:** format validation is a first-class step, not a hope. If we add an address, we validate it
  at write time and refuse a broken one.
- **Take:** sequential, stable ids in execution order. They are cheap to reference in a later turn or
  by a parent.
- **Refuse:** regenerating the whole task file on every planning pass. It makes the diff unreadable and
  destroys the identity of individual items.

### 5.7 Kiro — dotted requirement addresses

Kiro's spec has three files: `requirements.md` (user stories and EARS acceptance criteria),
`design.md`, and `tasks.md`. A third-party format reference documents the detail that matters here:
acceptance criteria are addressed as `<requirement>.<criterion>`, so `1.2` is Requirement 1's second
criterion, and each task ends with an italicised back-reference such as `_Requirements: 1.1, 2.3_`.
Tasks are a numbered checkbox list at most two levels deep.

Kiro's own documentation describes `tasks.md` as "a detailed implementation plan with discrete,
trackable tasks", with real-time status updates, and says that running a spec analyses the task list,
builds a dependency graph and groups independent tasks into waves.

- **Take:** the dotted address is the strongest precedent in this survey. It is short, stable,
  human-readable, and it means a task is *traceable* to a criterion without copying it. Our anchors
  should be at least this cheap and at least this stable.
- **Take:** dependencies are modelled on the task item, and the harness computes the waves. We already
  have dependencies and parentage on `WorkItem`, so this is a projection rather than new state.
- **Refuse:** writing status into the Markdown task file. Kiro does this because the file *is* the
  state. We should not: it turns every status flip into a commit and every concurrent writer into a
  merge conflict.

### 5.8 What the survey converges on

1. **Addresses, not copies.** Kiro's dotted criteria and spec-kit's story tags are both cheap
   traceability; neither inlines the specification.
2. **The harness displays; the tool does not restate.** Codex is explicit; Gemini's UI owns the list.
3. **Dependencies and delegation are planning concerns**, not an afterthought (Kiro's waves, Claude
   Code's shared task tool).
4. **Progressive disclosure beats pre-loading.** Claude Code's skills, and this repository's own
   skills, both work this way.
5. **Over-adherence is the failure mode to design against.** The list must be easy to revise, or the
   model defends it.

## 6. Proposed design

A three-layer model, one new authority, and a deliberately small tool surface.

### 6.1 Three layers, one owner per fact

| Layer | Content | Owner | Mutability | Audit |
|---|---|---|---|---|
| **Corpus** | Markdown: ADRs, registry, subsystems, implementation plans, closures | a Git repository managed by CodeGG | human or agent-authored, committed | `git log`, `git diff` |
| **Plan** | `WorkPlan` items: description, acceptance, evidence, dependencies, owner run | the durable store, revision-checked | frequent | session storage and events |
| **Checklist** | the in-turn window and its links | the `todo` store, bounded | constant | in-memory plus one table |

The corpus holds **intent**. The plan holds **structure**. The checklist holds **attention**. A status
never moves into the corpus, and instruction prose never moves into the checklist.

### 6.2 The corpus repository

One Git repository per **project** (not per session and not per worktree), managed by CodeGG, with the
same directory conventions as this repository's own `plans/` directory: `adrs/`,
`registry.md`, `subsystems/`, `implementation/`, `closure/`, and an optional `research/`.

Why per project and not per checkout: the property being bought is *stability*. A corpus that lives
inside a worktree is a per-worktree truth, so a step created in one checkout addresses a section that
may not exist in another, and a subagent confined to an isolated checkout sees a different corpus from
its parent. That defeats the purpose.

Why Git at all: diffs are the audit. A commit per turn that changed intent, authored by CodeGG, with a
message naming the session and turn, gives the user a reviewable history without asking the model to
write one.

**Location.** Two candidates, with the trade-off stated honestly:

- **Outside the workspace**, for example under the data directory keyed by project. One corpus shared by
  every session and worktree. Requires a new **read** grant, because the existing plan-file path
  already refuses anything outside `workspace_root` and records `plan_unavailable`.
- **Inside the workspace**, for example a `.codegg/plans/` directory that is its own repository. Zero new
  authority, because the ordinary read root already covers it. But per-worktree copies, and the corpus
  appears in the user's checkout unless ignored, in which case it is invisible to project Git anyway.

**Recommendation: outside the workspace, one per project.** The authority cost is real but narrow — a
single read-only root, never a writer root, never an execution root — and it is the only option that
delivers the stability the ask is about. §8 makes that the first ADR question rather than a silent
choice.

### 6.3 The address

An item gains one optional field:

~~~
plan_ref: {
  doc:    "implementation/agent-workstream-m005/003-writer-interposition.md",
  anchor: "7-work-packages",
  digest: "3a91c4d2"        // section digest, written by the harness, not by the model
}
~~~

- `doc` is relative to the corpus root and is validated: normalised, no traversal, inside the root,
  a `\.md` file.
- `anchor` is a GitHub-style heading slug by default. An author may pin an explicit `{#id}` suffix
  when a heading is likely to be reworded. Resolution chooses the first match; **more than one match is
  refused at write time** with a typed error asking for an explicit id, rather than silently linking to
  the wrong section.
- `digest` is computed by the harness from the resolved section body at link time and never accepted
  from the model. It is what makes staleness precise.
- Line numbers are **never** stored. They are resolved on read, because an edit above a section moves
  it.

The model writes the first two fields. The harness writes the third and reports it back.

### 6.4 Resolution, and why it uses the existing reader

Resolution has two moments:

**At write time — prove, do not inline.** The harness resolves the anchor, computes the digest, and
returns a one-line receipt. It does **not** return the section body. A broken or ambiguous address is a
typed refusal and the write does not land, consistent with the atomic-refusal rule the checklist
already has.

**At read time — locate, do not inline.** Detail on an item returns the resolved range and the digest
state, and the model then uses the ordinary `read` tool with `offset` and `limit`.

~~~
todowrite { action: "add", todos: [{
  content: "Mediate non-broker writers through the fence",
  status: "pending", priority: "high",
  plan_ref: { doc: "implementation/m005/003-writer-interposition.md", anchor: "7-work-packages" }
}]}
-> added 1 (ta_7f3); linked 003-writer-interposition.md §7 "Ordered work packages"
   14 lines, digest 3a91c4d2
~~~

~~~
todoread { item: "ta_7f3", detail: true }
-> ta_7f3 [pending] Mediate non-broker writers through the fence
   plan: implementation/m005/003-writer-interposition.md §7
   lines 214-227 · digest 3a91c4d2 · unchanged · 14 lines
~~~

Total cost of those two calls is roughly a hundred tokens, and the section itself is paid for only if
the agent chooses to read it. **No second reader is introduced**: the same `read` tool, the same
permission path, the same paging, the same bound. That is the efficiency answer in one sentence.

Three bounded outcomes rather than errors: `unchanged`, `changed` (digest differs, with the old and
new digest), and `unavailable` (corpus missing, doc deleted, or section gone), each with a reason.
An unavailable corpus must not stall a turn — the item still exists, only its instruction is out of
reach, and the agent is told so.

Detail resolution is capped: above a fixed number of lines (propose 60) it reports the range and says
to read it in pages. It never silently truncates a body, because a truncated instruction is a false
instruction.

### 6.5 Tool surface

Deliberately minimal, and every part optional.

| Surface | Change | Why |
|---|---|---|
| `todowrite` | optional `plan_ref` per item; the incremental `action` set from M001 | one field, validated, resolvable |
| `todoread` | `detail` on one item: resolves the address, reports range and digest | the resolution seam |
| `read` | unchanged | the body reader; do not invent a second one |
| `task` | optional `todos` at spawn; an action to add, remove or alter a child's items | delegation, at the boundary where parentage already lives |
| plan authoring | the existing `write` / `edit` through the writer fence, then a CodeGG commit | reuses the audit and the writer disposition; no new writer tool |

Two refusals worth naming:

- **No free-text `instructions` field on an item.** It duplicates the corpus, drifts from it, bloats
  every echo, and cannot be audited. If a user wants prose attached to a step, the prose belongs in a
  document and the item holds the address.
- **No new "plan" tool family for authoring.** A second writer surface would need its own disposition,
  its own guard entry and its own permission path to say what `write` already says. The mediated part
  is not the edit; it is *who may edit*, and that is a scope question.

### 6.6 Context placement

Split the injected block by how often it changes:

| Block | Tier | Content | Stability rule |
|---|---|---|---|
| `plan:spine` | `SlowChanging` | corpus manifest (doc paths and titles), pinned standing instructions, the item window with addresses | byte-identical whenever nothing changed; no timestamps, no counters, no revision numbers in the text |
| `todo:volatile` | `Volatile` | only if something genuinely changes per turn | empty in the common case |

The spine must not carry a "generated at" line or a turn counter. A single changing byte moves the
whole block out of the cached prefix, which is the opposite of the intent. If a consumer needs the
revision, it belongs in a parallel field or an event, not in the injected text.

This is also where the corpus earns its keep across compaction: compaction rewrites the transcript, not
the prompt-adjacent blocks and not the durable stores, so the spine survives by construction while the
narrative does not. The model loses the story and keeps the map. That is precisely the failure the ask
is trying to fix, and it is the same reason the block model already distinguishes
`Lossiness::SummaryOnly` from `ProjectedRecoverable`: an address makes planning *recoverable*
rather than summarised.

### 6.7 Delegation

Today a subagent is denied the checklist in three independent places — a hard-deny list, a
blocked-tool list that also blocks `plan_enter`, and a child task-state policy set to disabled. That
is a deliberate stance, and reversing it is a decision, not a cleanup.

Proposed:

- **A child gets its own checklist.** The `todo` table is already keyed by session, and a delegated
  run is a session, so no new store is needed. The child writes only its own items, and only through
  `todowrite`.
- **The child has no parameter with which to name another agent.** The strongest form of "cannot alter
  other agents' items" is that there is no API to express it. Not a check that refuses; an absence.
- **The parent may seed, add, remove and alter its direct children's items.** Authorisation keys on run
  parentage at the delegation boundary, where the relationship already is. Direct children only: no
  grandchildren, no siblings, no arbitrary sessions.
- **The corpus is read-only in child scope.** The child can read any planning document, and the corpus
  root is simply absent from its writable grant. This reuses the existing restricted-child profile
  rather than adding a mediator.
- **Status signalling is the child's only write.** `completed`, `blocked` and a short note. A child
  that believes the plan is wrong reports it through the note; the parent decides whether to change the
  plan. That keeps the corpus diff attributable to a single authority per run.
- **`conditionally closed` is a disposition, not a status.** Adding a sixth checklist status would
  touch every state machine, every transition table and every frontend for a distinction that is
  orthogonal to *where the item is*. Model it as a completion disposition — `done` or
  `done_with_residue` — rendered as `completed (residue)` and carried in the note. This repository
  already separates disposition from status for work acceptance, so the concept is native here.

An optional extension, named with its cost and **not** proposed for v1: a child *proposes* a bounded
patch to the plan and the parent approves it. It buys a shorter loop for a capable child and costs a
proposal store, an approval surface, a diff review and a new authority to get wrong. Defer it until a
real run shows the round trip through the parent is the bottleneck.

### 6.8 Authority and audit

- The corpus is canonical for intent. The durable store is canonical for state. Neither mirrors the
  other's job.
- CodeGG commits corpus changes at the end of a turn that changed intent, one commit, message naming
  session and turn. Never an empty commit.
- Working-tree edits are digest-visible before they are committed, and resolution reports `dirty`
  so a user can tell an audited instruction from a pending one.
- A single-owner guard, in the shape of the existing binding guard, keeps the corpus I/O in one module
  so a tool cannot reach the repository directly.
- The corpus root is a **read** grant only. It is not a writer root, not an execution root, and not a
  place a shell may cd into.

### 6.9 Inspectability

The corpus is a Git repository of Markdown, so the user's existing tools work: open the file, read the
diff, run `git log`. Beyond that, the surfaces that already exist are the right ones — the `Ctrl+T`
task overlay and the sessions panel — with two additions: an item row that shows its address and a
staleness marker, and a key that opens the addressed file in the editor panel at the resolved line. No
new UI framework, and no second viewer.

## 7. Optionality and ordinary ergonomics

The requirement is that none of this complicates the common case. Concretely:

- **No link is required.** An item without `plan_ref` behaves exactly as it does today; the schema
  field is optional and defaulted, and the injected text for an unlinked list is unchanged.
- **No corpus is required.** With no corpus configured, resolution is never attempted and the block
  contains no spine. The feature is absent, not degraded.
- **No child checklist is required.** A spawn without `todos` produces today's child; the child's
  checklist is available but empty.
- **The tool count does not grow.** `todowrite` and `todoread` gain optional parameters; the only
  new *capability* is on `task`, where delegation already lives.
- **One write per step, not per list.** The incremental operations are the reason a linked long-horizon
  list is affordable, and they are useful with no corpus at all.

A regression test should pin this: an unlinked, corpus-free session must produce byte-identical
injected text and the same tool results as the baseline. Optionality that is not tested is optionality
that quietly becomes mandatory.

## 8. Decisions required

**One ADR is required before a plan is written** — "planning corpus authority and delegated checklist
mediation". It would consume number 0069. The questions it must settle:

1. **Corpus location and identity.** Project-scoped outside the workspace (recommended) versus
   in-workspace and per-checkout. This is the decision that buys stability or does not.
2. **Read authority.** A new read-only root for the corpus: which component owns it, how it is
   registered, how it is excluded from writer and execution roots, and which guard asserts that.
3. **Who may write the corpus.** Agent-with-approval, user-only, or agent-freely with post-hoc audit.
   This determines whether plan edits need a permission prompt.
4. **Reversing the subagent stance.** The three denials were deliberate. The ADR should record why they
   are lifted, and what replaces them (isolation by absence of a target parameter, plus a read-only
   corpus grant).
5. **Disposition versus status** for `conditionally closed`, and whether it is stored or derived.
6. **Commit cadence** for the corpus: per turn, per change, or explicit.

Decisions that do **not** need the ADR and can be settled in the plan: the anchor grammar, the digest
algorithm, the section-size cap, the page default, the exact note bound, and the guard's file list.

## 9. Non-goals

1. **Not a plan database in Git.** Status and evidence stay in the durable store. Committing state to
   the corpus would produce a commit per status flip and a conflict per concurrent writer.
2. **Not instruction text on checklist items.** Addresses only.
3. **Not a sixth checklist status.** Disposition instead.
4. **Not a second Markdown parser** if a bounded section resolver can be shared. Note that
   `codegg-document` is a text buffer and edit crate, not a section parser, so a resolver is new code
   — it should be one small module with its own tests, not a document pipeline.
5. **Not a second body reader.** The ordinary `read` tool reads sections.
6. **Not an automatic mirror of the corpus into SQLite.** Store addresses and digests; never a second
   copy of the prose.
7. **Not a required workflow.** No link requirement, no corpus requirement, no child checklist
   requirement.
8. **Not a child-writable corpus** in v1, and no child proposal channel in v1.
9. **Not a new UI.** The task overlay and the editor panel are enough.
10. **Not a replacement for `WorkPlan`, `Goal` or the registry.** This is a linking and delegation
    layer over what exists.

## 10. What a later plan must prove

Research does not close a milestone; these are the properties a plan must test, in the order that
catches the most first.

1. **A broken address is refused at write time**, with a typed error naming the document and the
   anchor, and the previous list unchanged.
2. **An ambiguous anchor is refused**, not resolved to the first match.
3. **A section digest is section-scoped**: editing section A leaves section B's digest unchanged. This
   is the test that distinguishes the design from today's whole-file digest, and it should fail against
   a whole-file implementation.
4. **A changed section is reported as `changed`**, not silently followed, and the item is still
   readable and usable.
5. **The spine is byte-identical across turns when nothing changed** — the cache-stability test. It
   fails the moment a timestamp or counter creeps in.
6. **Twenty linked items inject under a stated byte ceiling**, with the measured value recorded.
7. **Resolution is bounded**: a 300-line section reports its range and refuses to inline.
8. **An unavailable corpus degrades**: the item remains, detail says `unavailable` with a reason, and
   the turn does not stall.
9. **A child cannot write the corpus**, asserted by the authority check rather than by reviewing the
   prompt.
10. **A child cannot name another agent's items**, asserted as an absent parameter, and **a parent can
    alter its direct child's items** while a grandchild's are refused.
11. **A compaction preserves the spine and the addresses**, and resolution still succeeds afterwards.
12. **Optionality**: an unlinked, corpus-free session produces byte-identical output to the baseline.
13. **The corpus grants no writer or execution authority**, asserted by the existing guards plus one
    new one in the shape of the binding guard.

Measurements to record rather than assert: tokens per linked item, tokens per spine block, the
compaction delta with and without a spine, and the number of corpus commits per session.

## 11. Open questions for the owner

1. Corpus location: project-scoped outside the workspace (recommended), or in-workspace per checkout?
2. Who authors the corpus — the user alone, the agent with approval, or the agent freely with audit?
3. One repository per project, or one per user with a subtree per project?
4. Should `conditionally closed` be a disposition (recommended) or a real status?
5. Is a parent's ability to edit a child's items on by default, or gated behind a spawn option?
6. Should the spine be injected whenever a corpus exists, or only when the session has an active plan?
7. Do we want the corpus exported into the checkout on request (a "save to workspace" analogue), or is
   out-of-tree permanently?

## 12. Sources

Opened and read in full or in relevant part during this research:

- `https://claude.dev/blog/seeing-like-an-agent/` — Claude Code team post, "Seeing like an agent".
  Used for the TodoWrite-to-Task-tool reversal, the sharing rationale and progressive disclosure.
- `https://raw.githubusercontent.com/github/spec-kit/main/templates/commands/tasks.md` — the actual
  `/tasks` command template. Used for the strict task-line format and the two addresses
  (`[US1]` and a file path).

Read from a search result rather than by opening the page (the page either was not fetched or returned
a consent interstitial):

- `https://github.com/openai/codex/blob/main/codex-rs/models-manager/prompt.md` — `update_plan`,
  the "do not repeat the full contents" instruction, and `explanation`.
- `https://geminicli.com/docs/tools/todos/` — `write_todos` arguments, the five statuses and
  `Ctrl+T`.
- `https://learnopencode.com/en/5-advanced/17-tools` — `todowrite` / `todoread`, experimental
  `plan_enter` / `plan_exit`, per-agent tool configuration.
- `https://kiro.dev/docs/specs/` — the three specification files and the dependency graph into waves.
  Fetching this page returned a cookie-consent interstitial rather than the content.
- `https://github.com/rbutera/Rennet/blob/main/docs/developing/reference/spec-formats/kiro.md` — a
  third-party format reference documenting Kiro's dotted `<requirement>.<criterion>` addresses and
  the `_Requirements: 1.1_` task back-reference. This is a description of Kiro's format by another
  project, not Kiro's own documentation.
- `https://dotpen.app/blog/cursor-plans-mac` — a third-party summary of Cursor's Plan Mode file
  location, including the home-directory default and `Save to workspace`.

Repository evidence is cited inline by symbol and module rather than by line number. No claim in this
record is derived from a runtime observation; the checklist block's cache tier and the whole-file plan
digest are both static reads of the code, and the token figures are estimates with their assumptions
stated.
