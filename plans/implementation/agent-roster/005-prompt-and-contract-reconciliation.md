# Agent Roster Milestone 005 — Prompt and Contract Reconciliation

Status: ready for handoff — M001 closed 2026-11-28; W1 preliminaries recorded 2026-11-28 (§17)
Repository baseline: `77f32ebed`

Source roadmap: `plans/subsystems/agent-roster-roadmap.md` §7 (M005)
Long-term requirements:
- `plans/000-long-term-specification.md` §4.2 (Explicit ownership)
- `plans/001-terminology-and-domain-model.md` §7 (Agent terms)

Applicable ADRs:
- `plans/adrs/ADR-0068-agent-roster-axes-are-declared-and-enforced.md` (accepted 2026-11-28; its `default` and `subagent` axes are what two of these repairs derive from)
- `plans/adrs/ADR-0069-verification-authority-is-classification-bound-execution.md` (**not** consumed here — this plan changes no authorization)

Primary class: **polish**, with one **correctness** item (F5)

## 1. Objective

The compiled system prompt must state only things that are true, and the two
documents that describe agent contracts must either be the text the model reads
or not exist.

Four findings remain open after M001–M004, and only one of them changes what a
model does:

| ID | Defect | Class | Where |
|---|---|---|---|
| F5 | The session agent is handed a **delegated run's** output contract | correctness | `src/agent/prompt.rs:65-72` |
| F3 | A contract document says subagents cannot spawn; two builtins allow it, and the real bound is depth | accuracy | `assets/prompts/contracts/subagent.md:11` |
| F6 | Both contract documents are read by nothing | reachability | `assets/prompts/contracts/` |
| F9 | Builtin agent names are string literals at twelve comparison or default sites | maintainability | eight files, enumerated in §3.4 |

The milestone is complete when the primary subject receives no
`subagent_output_contract`, no unreferenced prompt asset remains, and no
production comparison tests a name that a definition owns.

This plan does **not** change the roster schema (M001), does **not** grant or
withhold any tool (M003), and does **not** touch the delegated runtime's
preparation or finalization (M004).

## 2. Why this milestone is ready

The pieces are already narrowed to one seam each:

- **One prompt entry point.** `PromptCompiler`
  (`src/agent/prompt.rs:398`) is documented in its own doc comment as *the sole
  production prompt entry point*, and `PromptCompiler::compile` (`:402`)
  consumes one input struct, `PromptCompilerInput` (`:377-393`).
- **A finite, enumerated blast radius.** That struct is constructed at six
  production sites — `src/agent/turn_runtime.rs:1018`,
  `src/agent/worker.rs:2272`, `src/agent/worker.rs:3264`,
  `src/agent/provider_turn.rs:1372`, `crates/codegg-cli/src/main.rs:4062` and
  `:5519` — plus ten test sites in `src/agent/prompt.rs` itself.
- **The defect is one unconditional gate.** `if let Some(role) =
  ctx.agent.role.as_deref()` (`:65`) is the whole of F5; every builtin
  declares a role, so the arm is always taken.
- **Nothing to migrate.** The contract documents are read by no code path
  (§3.3), so either disposition — delete or adopt — is a repository change, not a
  runtime one.
- **One site already shows the intended shape.** `const VERIFIER_AGENT: &str =
  "verifier"` (`src/agent/convergence.rs:26`) is what the twelve in-place
  literals should have been.

**Why M001 is hard here.** M001 owns the roster declaration block that carries
the spawnable set — including the research addendum's predicate at
`src/agent/prompt.rs:146` — and it owns the `task.agent` enum. Two of this
milestone's repairs derive from M001's axes (the `subagent` axis replaces the
`== "research"` test; the `default` axis replaces the `== "build"` default
tests). Editing those lines before M001 lands would mean writing them twice, or
writing an interim rule M001 then deletes.

## 3. Current implementation evidence

### 3.1 F5 — the primary agent is handed a delegated subject's output contract

`src/agent/prompt.rs:65-72` pushes two blocks for **any** agent that declares
a role:

```rust
if let Some(role) = ctx.agent.role.as_deref() {
    blocks.push(PromptBlock::required(
        PromptBlockKind::RoleContract,
        &format!("agent:output:{role}"),
        subagent_output_contract(role),
    ));
    blocks.push(PromptBlock::required(
        PromptBlockKind::RoleContract,
        "agent:follow-up-output-precedence",
        delegated_follow_up_contract(),
    ));
}
```

`assets/agents/build.toml:3` declares `role = "executor"`, and the
`executor` arm of `subagent_output_contract` (`src/agent/prompt.rs:632`)
returns *"Output contract: Return a compact summary with: work performed, key
findings, files touched, and suggested next steps."* The session agent — the
principal that reads that summary from everyone else — is therefore told to
*return* one, with no parent to return it to.

The prompt then contains two adjacent, opposed instructions:

- `agent:role` leads with `role_contract`'s default arm (`:618`): *"You are an
  implementation agent. Inspect relevant files, make targeted changes, and verify
  them when possible."*
- `agent:output:executor` follows with *"Return a compact summary with: work
  performed …"*

Both blocks are `PromptBlockKind::RoleContract`, so
`blocks.sort_by_key(|block| block.kind.order())` (`:442`) puts them next to
each other. Nothing detects the contradiction:

- The duplicate-identity diagnostic (`:447`) is keyed on
  `(kind, source_id)`, and the ids differ (`agent:role` against
  `agent:output:executor`), so it reports nothing.
- No test asserts the **absence** of the output contract for a primary subject;
  the tests that touch it assert its presence for an explorer agent (`:960`) —
  which is correct, and is exactly why the primary case stayed invisible: the same
  assertion passes for both subjects.

### 3.2 F3 — a contract document contradicts two builtin definitions

`assets/prompts/contracts/subagent.md:11` says:

```
- Cannot spawn further subagents (depth limit enforced)
```

Three facts contradict it:

- `assets/agents/general.toml:12` and `assets/agents/research.toml:23` both set
  `task = "allow"` inside `[agent.permissions]`. A subagent **can** spawn.
- The real bound is depth, not permission: `TaskTool::max_depth` defaults to 3
  (`src/tool/task.rs:1178`, `:1217`) and is enforced by
  `next_durable_depth` (`:445`). A nested child also inherits its parent's
  writer fence (`src/tool/task.rs:414`).
- The sentence contradicts itself: it denies spawning and names the depth limit
  that permits it in the same clause.

What keeps this from being a shipped-prompt defect is §3.3: no model reads the
file. The spawn guidance a model does read is the research addendum
(`research_subagent_contract`, `src/agent/prompt.rs:604`), injected only when
the roster contains a `research` agent and the tool set contains `task`
(`:146`), plus `assets/prompts/agents/*.md` — which never mention spawning at
all.

### 3.3 F6 — both documents are read by nothing

- `scripts/generate_builtin_agents.py` resolves a prompt as
  `prompt_dir / f"{name}.md"` (`:314-317`) or from an explicit
  `prompt_file` key; it never addresses `prompts/contracts/`.
- No `include_str!` in the tree names `assets/prompts/`; the compiled-in
  asset corpora are the themes (`src/theme/registry.rs`) and the tool-advisor
  data.
- The only references in the repository are `plans/` narrative —
  `plans/closure/tool-programs/006-status.md:57-58` records that these two files
  were edited to add tool-program guidance, and the roster roadmap records that
  nothing reads them.

So the file that was edited to teach subagents about `tool_program` teaches
nobody. The guidance that reaches a model is the `&'static str` set in
`src/agent/prompt.rs`.

### 3.4 F9 — builtin names are string literals

Twelve comparison or default sites across eight production files:

| Site | Literal | What it actually means |
|---|---|---|
| `src/agent/agent_loop_factory.rs:70` | `== "build"` | the session default |
| `src/agent/loop.rs:375` | `== "build"` | the session default |
| `src/agent/worker.rs:1985` | `== "plan"` | plan mode |
| `src/agent/worker.rs:2230` | `== "plan"` | plan mode |
| `src/agent/worker.rs:2279` | `== "plan"` | `is_plan_mode` |
| `src/agent/worker.rs:2973` | `== "explore"` | the read-only explorer |
| `src/agent/worker.rs:3258` | `== "build"` | the session default |
| `src/agent/provider_turn.rs:1367` | `== "build"` | the session default |
| `src/agent/file_agents.rs:639` | prefers `== "build"` | `find_default_agent` |
| `src/agent/prompt.rs:146` | `== "research"` | spawnable research |
| `src/exec.rs:175` | defaults to `build` | the session default |
| `src/headless.rs:162` | defaults to `build` | the session default |

`src/agent/convergence.rs:26` already declares
`const VERIFIER_AGENT: &str = "verifier"` — the shape the twelve should take,
or the property they should test (`role`, or an axis) instead.

`src/agent/registry.rs:1182` and `:1207` compare a name inside tests and are
not part of this inventory.

## 4. Invariants that must not regress

- **I1 — one prompt entry point.** No second assembler, no prompt string built in
  a worker. Everything continues to flow through `PromptCompiler::compile`.
- **I2 — a declared subagent keeps its contract.** F5's repair must remove the
  contract from the primary subject only. A delegated `explore`, `research`,
  `verifier` or `security-review` run must still receive its role's output
  contract; the explorer test at `src/agent/prompt.rs:960` is the witness and
  must keep passing.
- **I3 — no defaulted subject.** `PromptSubject` gets no `Default` impl and the
  input field is not `Option`-shaped: a new construction site must fail to
  compile rather than silently compile a primary as delegated or the reverse.
- **I4 — a prompt names only agents the model was given.** The research addendum
  stays conditioned on the roster and the tool set; this milestone neither widens
  nor narrows the spawnable set (that is M001's, and M004's fallback).
- **I5 — deleting a document removes no shipped guidance.** The `&'static str`
  contracts in `prompt.rs` are the text a model reads; §3.3 establishes that and
  it must be re-checked before any deletion.
- **I6 — no dangling reference.** A deleted asset leaves no link in
  `architecture/`, `docs/` or a skill guide; the first-party skills guard
  already fails on an unresolvable relative link, and the new guard in §6.5 covers
  the asset side.

## 5. Scope

In scope:

- the `PromptSubject` gate in `src/agent/prompt.rs` and its six production
  construction sites;
- the disposition of `assets/prompts/contracts/`;
- role- and axis-derived replacements for the twelve name literals, plus one
  module that owns the names that genuinely remain names;
- one guard with a `--self-test`, wired into `quick` and CI;
- the test and documentation updates those changes require.

Out of scope, recorded rather than implied:

- **A new primary output contract.** F5's minimal repair is to stop sending the
  delegated contract. Inventing a primary-shaped replacement is a prompt-content
  decision with no evidence of a gap, and it would change every session's prompt
  for a defect nobody reported. §16 records it as the follow-up if one is ever
  wanted.
- **The `capability` field.** ADR-0069's field is M003's. If M003 lands first,
  §6.4's `role`-derived predicates may be re-expressed against it; this plan
  does not wait for that and does not pre-empt it.
- **Roster schema, spawn refusal, the `task.agent` enum, picker surfaces** —
  M001 and M002.
- **Delegated runtime preparation and finalization** — M004.
- **Any permission change.** No rule is added, removed or reordered; the
  verifier's execution authority is M003, and its `VERIFIER_DENIED_TOOLS`
  superset is untouched.
- **Rewriting prompt prose.** No contract text is improved for style; only text
  that is *false* is corrected, and F5 is corrected by not sending it.

## 6. Required production changes

### 6.1 Gate the output contract on the subject, not on the role

Add to `src/agent/prompt.rs`:

```rust
/// Which subject a compile is producing instructions for.
///
/// A primary subject is the principal that reads results; a delegated subject
/// is the run that returns one. The output contract is written for the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptSubject {
    Primary,
    Delegated,
}
```

- `PromptCompilerInput` gains `pub subject: PromptSubject`.
- `PromptContext` gains the same field, so the test-facing
  `assemble_system_prompt_with_profile` stays representative: the wrapper
  forwards the subject instead of assuming one.
- `build_base_prompt_blocks` pushes `agent:output:{role}` only when
  `ctx.subject == PromptSubject::Delegated`.
- Each of the six production sites passes a subject it can justify. W1 (§7)
  establishes the answer per site; a site that still cannot answer does not
  guess (§14).

### 6.2 The follow-up contract keeps its current gate

`delegated_follow_up_contract` (`src/agent/prompt.rs:490`) is *"Treat a
follow-up as the current task direction …"* — true for any agent, not only a
delegated one. The two pushes are split: the output contract becomes
subject-gated, the follow-up contract keeps the `role.is_some()` gate.
Collapsing both into one condition would silently drop guidance from every
primary turn, which is a behaviour change this milestone has no evidence for.

### 6.3 Decide the fate of the contract documents

Two admissible outcomes; this plan recommends the first.

**(a) Delete the directory.** The documents are unreachable (§3.3), their
`subagent.md` claim is false (§3.2), and the text a model reads is the Rust
`&'static str` set. Deletion removes a second, divergent copy of the contracts
and the standing obligation to keep it equal to the compiled one.

**(b) Make them the compiled source** through `include_str!`. Rejected as the
default because it moves prompt text outside the compiler's block and fingerprint
model and outside the generator's `prompt_file` convention, and because the
model-visible strings already carry tests. If an owner chooses (b) anyway,
`subagent.md:11` must be corrected in the same change to *"may spawn when the
definition allows `task` and the depth limit (`max_depth`, default 3)
permits it"*.

Either outcome lands with §6.5's second rule, so a third unreferenced prompt
asset cannot appear.

### 6.4 Replace the name literals with the property they test

| Site(s) | Replacement |
|---|---|
| `worker.rs:1985`, `:2230`, `:2279` (`== "plan"`) | `Agent::is_planner()`, defined as `role.as_deref() == Some("planner")` — `plan.toml` already declares that role |
| `worker.rs:2973` (`== "explore"`) | `role.as_deref() == Some("explorer")` |
| `agent_loop_factory.rs:70`, `loop.rs:375`, `worker.rs:3258`, `provider_turn.rs:1367`, `file_agents.rs:639` (`== "build"`) | M001's `default` axis: exactly one agent carries it and `find_default_agent` answers from the roster |
| `exec.rs:175`, `headless.rs:162` (`unwrap_or_else("build")`) | the names module's `BUILD` constant. Neither site holds a roster, so neither acquires a second registry read to avoid one constant |
| `prompt.rs:146` (`== "research"`) | M001's `subagent` axis plus `role == "researcher"` |
| `convergence.rs:26` | unchanged — it is the shape the rest take |

One module (proposed `src/agent/names.rs`) owns every name constant that
remains a name. A literal that is really a property is not moved into it; it is
replaced by the property.

### 6.5 One guard, two rules

`scripts/check_agent_identity_literals.py`, wired into
`scripts/verify.sh quick` and CI, with a `--self-test` per rule:

1. **No new name literal.** A production site may not compare a string literal
   against an agent name (`==`, `!=`, `matches!`, or as an
   `unwrap_or_else` default) outside the names module. The rule reads the
   builtin name set from `assets/agents/*.toml`, so adding an agent does not
   require editing the guard.
2. **No unreferenced prompt asset.** Every file under `assets/prompts/` is
   referenced by a `prompt_file` key in a `.toml`, by the generator's
   `{name}.md` convention, or by an `include_str!`. An emptied
   `prompts/contracts/` satisfies it trivially; a leftover file does not.

The self-test injects one literal and one orphaned asset and proves the guard
rejects both — a guard that cannot fail protects nothing.

## 7. Ordered work packages

**W1 — measure (read-only, no edits).** Enumerate every production
`PromptCompilerInput` construction site and answer one question per site: *is
this compile producing instructions for the principal that reads results, or for
a run that returns one?* Capture the compiled prompt for `build`, `plan`,
`general`, `explore`, `research` and `verifier` before any change, and
check whether anything compares the prompt fingerprint across turns.
Deliverable: the per-site answer and the before fingerprints.

**W2 — the subject (F5, the correctness half).** §6.1 and §6.2, with the six
production sites and the ten test sites in `prompt.rs` updated so each test
names the subject it asserts for. This package alone discharges F5 and is safe to
ship by itself.

**W3 — the predicates (F9).** §6.4 plus the names module. W3 edits
`src/agent/worker.rs` in four places W2 also touches, so the two run serially,
W2 first.

**W4 — the documents (F3, F6).** §6.3, the §6.5 guard and its wiring. W4 shares
no file with W2 or W3 and can run before or after either.

**W5 — documentation and receipts.** §12, the closure record, and the roadmap's
§12 status row.

## 8. Failure, cancellation, restart, contention semantics

This milestone adds no durable state, no background work, no lock and no retry
path.

- **A missing subject is a compile error**, not a runtime default (I3). The
  failure it prevents is a wrong prompt, which no runtime check could observe.
- **The prompt fingerprint changes** for every affected agent. That is the
  intended and visible consequence; §9 bounds it.
- **Nothing here is cancellable or restart-sensitive.** A prompt is compiled per
  attempt and held in memory.
- **No contention.** The changes are pure functions over an in-memory roster plus
  one new module of constants.

## 9. Compatibility and migration

- **No storage, protocol or migration change.** No `STORAGE_LAYOUT_VERSION`
  bump, no projection field, no wire variant.
- **The prompt fingerprint** (`CompiledPrompt.fingerprint`,
  `src/agent/prompt.rs:372`) is threaded into the loop's services
  (`src/agent/loop.rs:758`) and read at `:714`; it is not written to durable
  storage — W1 confirms this rather than assuming it. A changed prompt therefore
  changes a per-turn key and needs no migration, but the change must be
  **recorded**, because anything comparing fingerprints across turns will see a
  difference and that difference is correct.
- **Config compatibility is untouched.** F5 is not a config option. A user who
  wrote an agent with a role keeps that role and keeps everything except the
  delegated output contract on the primary path.
- **Deleting `assets/prompts/contracts/`** is a repository-only change: no
  config key, packaging step or runtime path names it (§3.3).
- **Existing tests that assert the output contract** for placeholder agents in
  `prompt.rs` will need a subject. That is a deliberate test edit, not a
  compatibility break.

## 10. Required tests

New or changed, in `src/agent/prompt.rs` unless stated:

- `primary_subject_has_no_delegated_output_contract` — compile for the
  `build` definition with `PromptSubject::Primary` and assert the text carries
  `role_contract`'s implementation sentence and **not**
  `Output contract: Return a compact summary`. This is the F5 regression.
- `delegated_subject_keeps_its_role_output_contract` — the same definition with
  `PromptSubject::Delegated` asserts the contract **is** present. F5 cannot be
  "fixed" by deleting the contract for everyone (I2).
- `follow_up_contract_is_present_for_both_subjects` — pins the split in §6.2 so
  a later refactor cannot collapse it.
- `plan_mode_is_derived_from_role_not_name` — a fixture agent named
  `planner-x` with `role = "planner"` still sets plan mode; a fixture named
  `plan` with `role = "executor"` does not. This proves the literal is gone
  rather than renamed.
- `default_agent_is_the_declared_default_not_the_name_build` (in
  `src/agent/file_agents.rs` or `worker.rs`) — a roster whose default is named
  something else resolves as the session default, and a roster with no declared
  default is a typed refusal rather than a fallback to `build`.
- `check_agent_identity_literals.py --self-test` — two injected defects, both
  rejected.

Each new assertion must be shown to fail on the pre-change tree. A test that
passes before and after proves nothing about either.

## 11. Required verification commands

```bash
cargo test -p codegg --lib agent::
cargo test -p codegg-tui
python3 scripts/generate_builtin_agents.py --check
python3 scripts/check_agent_identity_literals.py
python3 scripts/check_agent_identity_literals.py --self-test
python3 scripts/check_execution_ownership.py
scripts/verify.sh scoped
scripts/verify.sh quick
```

`scripts/verify.sh quick` is the closing gate: rustfmt, the two
generated-asset checks, the guard scripts and a workspace check. A green CI run
is not a substitute, because CI runs a strict subset of `quick`.

## 12. Documentation updates

- `architecture/agent.md` — the prompt-compilation section gains the subject:
  what it is, which block it gates, and why the follow-up contract is not gated
  with it.
- `architecture/agent.md` (or wherever agent authoring is described) — the
  role-to-contract mapping, so an author knows a `role` buys an output contract
  only on the delegated path.
- `plans/subsystems/agent-roster-roadmap.md` §12 — M005's status row.
- `plans/registry.md` — M005's blocker row.
- If §6.3(a) is chosen, the deletion is recorded in the new closure record.
  `plans/closure/tool-programs/006-status.md` is a historical record and is
  **not** edited; the closure record carries the correction instead.

## 13. Acceptance criteria

- The session agent's compiled prompt contains no `agent:output:*` block, for
  every builtin that can be selected as the session agent.
- A delegated `explore`, `research`, `verifier` or `security-review` run
  still receives its role's output contract.
- `PromptSubject` has no default; all six production construction sites pass one
  explicitly.
- No file under `assets/prompts/` is unreferenced.
- No production comparison tests an agent name literal outside the names module;
  `check_agent_identity_literals.py` passes and its `--self-test` passes.
- Every new test has a recorded baseline-red run.
- `scripts/verify.sh quick` passes.

## 14. Stop conditions

- **A construction site cannot answer its subject.** If W1 cannot establish from
  the code in front of it whether a site compiles for a primary or a delegated
  subject, stop and report the site. Guessing there is how a delegated contract
  reaches a principal, or vanishes from a child.
- **The subject would need a default.** If threading it requires a `Default`
  impl, a `#[serde(default)]` or an `Option` to keep a call site compiling,
  stop: that is I3 failing silently.
- **The default agent cannot be resolved without the name before M001.** Then
  W3's default half waits for M001 rather than adding a second registry read to
  `exec.rs` or `headless.rs`.
- **Removing the block changes something else.** If a diff of the compiled prompt
  shows a change beyond the removed `agent:output:*` block — sort order, a
  duplicate diagnostic, a skill or instruction block — stop and report the
  interaction instead of adjusting expectations.
- **The fingerprint turns out to be durable.** If W1 finds it stored or compared
  across turns in a durable record, stop: that is a migration decision, not a
  polish one.
- **Deleting the documents breaks an unexpected link.** Fix the link; do not
  restore the file to keep a reference green.

## 15. Closure evidence required

- W1's per-site subject table and the before and after fingerprints for the six
  agents named in §7.
- The baseline-red run for each new test and the green run after it.
- `check_agent_identity_literals.py --self-test` output showing both injected
  defects rejected.
- The complete `PromptCompilerInput` site list, showing six production and ten
  test sites and that none is defaulted.
- If §6.3(a): the removal diff plus a repository-wide search proving no reference
  remains outside `plans/` narrative.
- A `scripts/verify.sh quick` receipt naming the commit it ran against.

## 16. Handoff notes

- **W2 is the whole of the correctness item and is independently shippable.**
  W3–W5 are polish. If the line is cut short, F5 is the finding that must still
  land, because it changes what every session's model is told to do.
- **Do not invent a primary output contract here.** If a principal's reporting
  behaviour ever proves weak, that is a new finding with its own evidence — not
  the removal of F5's gate.
- **Do not convert `convergence.rs:26` into a literal** while unifying the rest;
  it is the pattern being generalised.
- **If M003 lands first**, §6.4's `role`-derived predicates may be re-expressed
  against the `capability` field, but only where a capability genuinely answers
  the question. "Is this agent the session default" is an axis, not a capability,
  and stays with M001's `default`.
- **If M004 takes its fallback** and removes `research` or `security-review`
  from the spawnable set, §6.4's research predicate and §6.2's addendum gating
  move with it; do not leave a prompt advertising an agent the roster refuses.

## 17. W1 preliminaries (2026-11-28)

Four of this plan's anchors moved before the milestone started, because M001/M002/M004 landed
first. Full detail: `plans/closure/agent-roster/005-status.md` §1.

1. **§3.4's default half is already discharged, by the property rather than a constant.**
   `src/exec.rs:187`, `src/headless.rs:172` and `src/agent/loop.rs:374` all call
   `file_agents::find_default_agent`, which resolves M001's `default` axis and never tests a name.
   §6.4's row proposing a `names::BUILD` constant for `exec.rs` and `headless.rs` is superseded: a
   constant there would be a regression back to a name.
2. **§3.4's research row is already discharged.** `prompt.rs:146`'s `== "research"` is now
   `resolved_axes().1` (the `subagent` axis), and the block it gates is
   `spawnable_agent_roster_contract`, not `research_subagent_contract`.
3. **§6.4's remaining literal sites, re-derived:** `agent_loop_factory.rs:70` and
   `provider_turn.rs:1367` (`== "build"` → `find_default_agent`); `worker.rs:2128`, `:2373`,
   `:2441` (`== "plan"` → `role == "planner"`); `worker.rs:3147` (`== "explore"` →
   `role == "explorer"`); and `worker.rs:3536` (`== "research"`), which is **not in §3.4's
   twelve** and must be handled.
4. **§6.1's "six production sites" is a miscount — there are three.** Measured against
   `#[cfg(test)]` boundaries: `turn_runtime.rs:1046` (Primary), `worker.rs:2434` (Delegated),
   `cli/main.rs:4062` (Primary). `worker.rs:3438`, `worker.rs:3556`, `provider_turn.rs:1372` and
   `cli/main.rs:5519` are test helpers, subject as tabulated in the closure record. Every
   production site answers its subject from the code in front of it, so §14's first stop condition
   does not fire.
5. **§10's "no declared default is a typed refusal" needs a corrected premise.**
   `find_default_agent` already never tests a name, but it falls back: declared `default`
   (alphabetically first) → first `selectable` → first. Making that a typed refusal would undo
   M002's shipped chain with no finding behind it. Test the property that matters — a roster whose
   declared default is named something else resolves to it — and record the deviation.
