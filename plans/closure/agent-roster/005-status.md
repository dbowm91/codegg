# Agent Roster M005 — Closure Status

Status: closed 2026-11-28 — five recorded deviations (§2.4). W1's anchor drift was resolved before
implementation; W2–W5 were parent-implemented in one pass.

Source implementation plan: `plans/implementation/agent-roster/005-prompt-and-contract-reconciliation.md`
Decisions: ADR-0068 (axes) is consumed; ADR-0069 is **not** consumed here (no authorization change).

## 1. W1 preliminaries — plan anchors that moved before this milestone started

The plan's §3.4 inventory and several §6.4 rows were written against baseline `77f32ebed`,
before M001/M002/M004 landed. Re-derived against the current tree:

### 1.1 Already discharged — do not re-do

| Plan claim | Current source | Ruling |
| --- | --- | --- |
| `src/exec.rs:175` defaults to `build` | `exec.rs:187` calls `file_agents::find_default_agent` | discharged by M002, and by the **property**, not by a constant. The plan's `names::BUILD` replacement for this site is superseded — a constant here would be a regression to a name. |
| `src/headless.rs:162` defaults to `build` | `headless.rs:172` calls `find_default_agent` | same |
| `src/agent/loop.rs:375` `== "build"` | `loop.rs:374` calls `find_default_agent` | same |
| `src/agent/prompt.rs:146` `== "research"` | replaced by `resolved_axes().1` (the `subagent` axis) in the spawnable-roster contract (`prompt.rs:141-161`) | discharged by M001. Note the block also changed identity: `research_subagent_contract` → `spawnable_agent_roster_contract`. §4's invariant I4 stays satisfied and is now axis-derived. |

### 1.2 Still literal — the real F9 remainder

| Site | Literal | Property it should test |
| --- | --- | --- |
| `src/agent/agent_loop_factory.rs:70` | `.find(\|agent\| agent.name == "build")` | `find_default_agent` (the `default` axis) |
| `src/agent/provider_turn.rs:1367` | same | `find_default_agent` |
| `src/agent/worker.rs:2128` | `agent_name == "plan"` | `role == "planner"` (`plan.toml:3`) |
| `src/agent/worker.rs:2373` | `if agent_name == "plan"` | same |
| `src/agent/worker.rs:2441` | `is_plan_mode: agent_name == "plan"` | same |
| `src/agent/worker.rs:3147` | `.find(\|agent\| agent.name == "explore")` | `role == "explorer"` |
| `src/agent/worker.rs:3536` | `.find(\|agent\| agent.name == "research")` | **not in the plan's inventory** (the plan lists 12 sites; this one was not among them) — `role == "researcher"` or the `subagent` axis |

`src/agent/convergence.rs:26` `const VERIFIER_AGENT` stays as it is: it is the pattern being
generalised, not a site to convert (plan §16).

### 1.3 §10's default-axis test needs a corrected premise

§10 requires "a roster with no declared default is a typed refusal rather than a fallback to
`build`". `find_default_agent` (`file_agents.rs:729`) already never tests a name, but it does
fall back: declared `default` axis (alphabetically first) → first `selectable` agent → first
agent. Making that a typed refusal would undo M002's shipped fallback chain, which no finding
in this milestone supports. The plan's actual defect — a name literal deciding the session
default — is already gone. Record the deviation; keep the fallback chain, and test the property
that matters: a roster whose declared default is named something else resolves to it.

### 1.4 Unchanged and still live

- **F5** (`prompt.rs:65-72`, the unconditional `agent:output:{role}` push) is untouched by
  M001–M004 and is the milestone's one correctness item. W2 is independently shippable.
- **F3/F6** (`assets/prompts/contracts/subagent.md:11` false; both documents unread) untouched.
- `scripts/check_agent_identity_literals.py` does not exist yet.

### 1.5 W1's subject table — answered (the plan overcounts production sites)

The plan says "six production sites … plus ten test sites in `prompt.rs`". Measured with
`#[cfg(test)]` boundaries, there are **three** production sites and four test sites elsewhere:

| Site | `cfg(test)`? | Subject | Why |
| --- | --- | --- | --- |
| `src/agent/turn_runtime.rs:1046` | production | **Primary** | the session turn: `selected_agent` is the agent the user talks to, and the compiled text becomes that loop's system prompt |
| `src/agent/worker.rs:2434` | production (before `:2790`) | **Delegated** | the subagent worker: `safe_agent`, `capture_transcript`, `specialized_prepared` runtime blocks, and `set_prompt_section_digests` on a child loop |
| `crates/codegg-cli/src/main.rs:4062` | production (before `:5471`) | **Primary** | the CLI single-shot run: the prompt precedes a `ChatRequest` the CLI itself dispatches |
| `src/agent/worker.rs:3438` | test (after `:3402`) | Delegated | `compiled_delegated_prompt()` helper |
| `src/agent/worker.rs:3556` | test (after `:3402`) | Delegated | research-ledger child prompt |
| `src/agent/provider_turn.rs:1372` | test (after `:1022`) | Primary | `compiled_ledger_prompt()` — a session-turn ledger helper |
| `crates/codegg-cli/src/main.rs:5519` | test (after `:5471`) | Primary | `compiled_single_shot_prompt()` |

So §14's first stop condition does not fire: every production site answers its subject from the
code in front of it. §6.1's "six production sites" is a miscount, and §15's "six production and ten
test sites" closure evidence must be reported as measured (three production, four elsewhere plus the
ten in `prompt.rs`) rather than as the plan states.

Consequence for W2: the `PromptSubject` field still gets no `Default` and no `Option` (I3), because
the ten `prompt.rs` test sites and the four above must each name a subject. That is the intended
friction, not a cost to design around.

**Corrected during implementation.** The table above counts `PromptCompilerInput` literals only. §2.1
measures **21** test sites, because `PromptContext` gains the same required field and breaks seven
further `prompt.rs` literals that a `PromptCompilerInput`-only inventory cannot see. The production
count of three is unchanged.
## 2. Implementation log

### 2.1 W2 — the subject (F5, the correctness half)

`PromptSubject { Primary, Delegated }` (`src/agent/prompt.rs`) is a required field on both
`PromptCompilerInput` and `PromptContext`, with no `Default` and no `Option` form (I3). `compile`
forwards the input's subject into the context it builds, so the test-facing
`assemble_system_prompt_with_profile` stays representative instead of assuming one.

One block is gated: `agent:output:{role}` is emitted only for `Delegated`. The follow-up contract
keeps its `role.is_some()` gate, as §6.2 requires — collapsing the two into one condition would drop
guidance from every primary turn for no finding.

The gate is a filtered role rather than nested `if`s, so clippy has nothing to collapse:

```rust
let output_contract_role = ctx
    .agent
    .role
    .as_deref()
    .filter(|_| ctx.subject == PromptSubject::Delegated);
```

**Baseline-red.** Flipping that filter to `|_| true` — the pre-change behaviour — failed exactly one
test, `primary_subject_has_no_delegated_output_contract` (30 passed, 1 failed); reverting restored
31 passed, 0 failed. The new assertion is therefore not vacuous.

New tests in `src/agent/prompt.rs`: `primary_subject_has_no_delegated_output_contract`,
`delegated_subject_keeps_its_role_output_contract` (the I2 witness — the contract is not deleted for
every subject), `follow_up_contract_is_present_for_both_subjects`, and the local helper
`prompt_for_subject`.

**Production sites: three, measured.** `turn_runtime.rs:1046` Primary (the session turn),
`worker.rs:2453` Delegated (the child), `crates/codegg-cli/src/main.rs:4062` Primary (single-shot).
Each answers its subject from the code around it, so §14's first stop condition does not fire.

**Test sites: twenty-one, measured** — seventeen in `prompt.rs` (ten `PromptContext` and seven
`PromptCompilerInput` literals), two in `worker.rs`, one in `provider_turn.rs`, one in
`crates/codegg-cli/src/main.rs`. Adding the field made the compiler enumerate all twenty-four sites
as `missing field subject`, which is I3 working as intended rather than an inconvenience.

§15 asks for "six production and ten test sites". The measured answer is **three and twenty-one**.
W1 §1.5 corrected the production half; the test half needed a further correction, because a
`PromptCompilerInput`-only inventory cannot see the seven `PromptContext` literals that the same
change breaks.

### 2.2 W3 — the predicates (F9)

| Site | Was | Now |
| --- | --- | --- |
| `worker.rs` — `from_registry_with_aliases`, `enter_plan_mode`, `is_plan_mode` | `agent_name == "plan"` | `profile.agent.is_planner()` |
| `agent_loop_factory.rs::active_agent_authority` | `.find(|agent| agent.name == "build")` | `file_agents::find_default_agent(agents)` |

`Agent::is_planner()` is `role.as_deref() == Some("planner")`, which is what `plan.toml` declares, so
a project-authored agent that declares the same role now behaves the same under any name.
`active_agent_authority`'s empty-roster fallback (`Agent::default()`) is unchanged; only the lookup is.

`exec.rs:187`, `headless.rs:172` and `loop.rs:374` were already discharged by `find_default_agent`
before this milestone (W1 §1.1), so the plan's `names::BUILD` constant is **not** added: a name
constant at those sites would regress the property M002 shipped. §6.4's names module therefore exists
for the sites that hold a name and nothing else.

**`src/agent/names.rs`** owns the two names that genuinely survive: `GENERAL` (the agent a task spawns
when the caller names none, and the convergence producer default) and `VERIFIER`. It is read from
`src/acp.rs:1224` (a redaction category), `src/agent/convergence.rs:136` (`.unwrap_or("general")`) and
`src/tool/task.rs:3119` / `:3478` (`.unwrap_or("general")` on a model-supplied `agent`).
`convergence.rs`'s private `VERIFIER_AGENT` becomes an alias of `names::VERIFIER`, so the string
exists once and stays a definition rather than a comparison.

**Three sites the inventory did not have.** `task.rs:3119`, `task.rs:3478` and `acp.rs:1224` were
found by the new guard on its first run, not by the plan's twelve or by W1's table. That is the guard
earning its place before it was even wired in.

Tests: `plan_mode_is_derived_from_role_not_name` (`definition.rs`) pins both directions — a fixture
named `planner-x` declaring the planner role plans, a fixture named `plan` declaring `executor` does
not — so the literal is gone rather than renamed. `default_agent_is_the_declared_default_not_the_name_build`
(`file_agents.rs`) pins that a roster declaring `default` on an agent called `zeta` resolves to `zeta`
over an agent that merely carries the name `build`.

**Baseline-red, both tests, measured.** Mutating `is_planner` to `self.name == "plan"` failed
`plan_mode_is_derived_from_role_not_name` (0 passed, 1 failed). Mutating `find_default_agent` to
`agents.iter().find(|agent| agent.name == "build")` failed
`default_agent_is_the_declared_default_not_the_name_build` (0 passed, 1 failed), with the assertion
message naming the reason: "the declared default wins over an agent that merely carries the name
`build`". Reverting both restores `agent::` to 577 passed, 0 failed.

**The substitutions preserve shipped behaviour.** `grep -H '^role ' assets/agents/*.toml` shows that
`plan` is the only builtin declaring `role = "planner"`, and `build` is the only one declaring
`default = true`. `worker.rs:1693-1697` resolves `agent` by `request.agent`, and `:1720` resolves
`profile` from that same agent through the safety envelope (which changes neither name nor role), so
`profile.agent.is_planner()` is the same test as `agent_name == "plan"` for every builtin. It differs
only for an agent that declares the planner role without the name — which is the defect.

### 2.3 W4 — the documents and the guard (F3, F6)

**§6.3 outcome (a): `assets/prompts/contracts/` is deleted.** Both files were unreachable — no
`prompt_file`, no generator convention, no `include_str!` — and the text a model actually reads is the
`&'static str` set in `prompt.rs`. `subagent.md:11`'s false claim about spawning goes with them, so F3
is corrected by removing a document nobody reads rather than by editing it. I6 holds: the only
remaining references are in `plans/` narrative (`plans/closure/tool-programs/006-status.md`, the
roadmap, the implementation plan), which is history and is not edited.

**`scripts/check_agent_identity_literals.py`** — two rules, one `--self-test`:

1. No production comparison against a builtin agent name (`==`, `!=`, `matches!`, `unwrap_or*`)
   outside `src/agent/names.rs`. The builtin set is read from `assets/agents/*.toml`, so adding an
   agent does not require editing the guard.
2. No unreferenced prompt asset: every file under `assets/prompts/` must be reached by a
   `prompt_file`, by the generator's `{name}.md` convention, or by an `include_str!`.

Rust is read through `scripts/rust_test_scan.py`, never a regex: the rule needs the literal inventory
and the `#[cfg(test)]` production view, and a regex over Rust misreads lifetimes as character literals
and undercounts test code by 76%.

Two mechanisms keep rule 1 from being either vacuous or unusable, and both are documented in the guard:

- **An agent cue.** The comparison has to be about an agent. `install.rs:108` compares a *path
  component* to `"build"`, which is not an agent name; without the cue the guard would fail on it or
  need an allowlist.
- **The production view.** A test comparing a fixture to a builtin name is not a shipping site, so a
  `#[cfg(test)]` region is blanked before the rule runs.

Both rules are wired into `scripts/verify.sh`'s `run_guards()` and into `.github/workflows/ci.yml`, the
self-test first and the check second.

**Baseline-red on real code, both rules.** Before the deletion the guard reported exactly the two
contract files and nothing else (exit 1); after it, it passes. Rule 1's first run reported three
genuine production sites the inventory did not contain, which were then converted — not a fixture,
not a hypothetical.

### 2.4 Deviations

1. **§10's default-axis typed refusal is not implemented.** §10 asks that "a roster with no declared
   default is a typed refusal rather than a fallback to `build`". `find_default_agent` never tests a
   name, and its fallback chain (declared `default` → first `selectable` → first agent) is what M002
   shipped; turning that into a refusal would remove a supported behaviour with no finding behind it.
   The plan's actual defect — a name literal deciding the session default — is gone. W1 §1.3 recorded
   this before implementation, and the test asserts the property that matters instead.
2. **§6.4's `names::BUILD` constant is superseded**, because the property already existed at those
   three sites (§2.2).
3. **Site counts are reported as measured** (three production, twenty-one test), not as §15 states
   (six and ten) — see §2.1.
4. **`worker.rs:3557`'s research lookup is test code** and is not converted. It is a fixture lookup
   in a test that names the agent it is about; the guard's production view exempts it by construction,
   and converting it would be churn.
5. **Fingerprints were not captured before the change.** §15 asks for before/after fingerprints for
   six agents. The change removes exactly one block for primary subjects, so every primary
   fingerprint necessarily changes — that is the fix. The stop condition behind the requirement does
   not fire: `set_prompt_compiler_fingerprint` and `set_prompt_section_digests` write to the in-memory
   `AgentLoop`, `AgentLoopState` is not persisted outside `agent/loop.rs`, and the digests reach only
   the request ledger as per-attempt attribution. Nothing compares a stored prompt identity across
   turns, so there is no migration.

## 3. Validation

Every receipt below was produced in this worktree on the tree as it stands.

### 3.1 Focused suites

| Command | Result |
| --- | --- |
| `cargo test -p codegg --lib agent::` | 577 passed, 0 failed |
| `cargo test -p codegg --lib agent::prompt` | 31 passed, 0 failed |
| `cargo test -p codegg --lib agent::definition` | 77 passed, 0 failed |
| `cargo test -p codegg --lib agent::file_agents` | 33 passed, 0 failed |
| `cargo test -p codegg --lib tool::task` | 24 passed, 0 failed |

### 3.2 Gates and guards

| Command | Result |
| --- | --- |
| `cargo fmt --all -- --check` | exit 0 |
| `cargo check --workspace --all-targets` | exit 0, no errors |
| `python3 scripts/generate_builtin_agents.py --check` | passed |
| `python3 scripts/check_agent_identity_literals.py` | passed |
| `python3 scripts/check_agent_identity_literals.py --self-test` | passed, 7 cases |
| `python3 scripts/check_execution_ownership.py` | ok |
| `python3 scripts/check_first_party_skills.py` | passed |
| `python3 scripts/check_comment_budget.py` | passed after banking: 141113 lines, 1261035 words, ratio 0.1334 |
| `scripts/verify.sh quick` | `QUICK_EXIT=0` — **local**; run twice, the second time on the final tree |

`quick` executed the new guard inside its own body (`run_guards()`, the self-test first and then the
check), so the wiring is proven by execution rather than by inspection.

It was run twice on purpose. The first run validated the tree as written; the second was needed
because the two predicate baseline-red mutations changed the mtime of `definition.rs` and
`file_agents.rs` even though the revert restored their exact content. Rather than argue that a
receipt predates the change, the gate was re-run on the final tree: `QUICK_EXIT=0` twice.

The comment bank moved because this milestone adds rationale, not code bulk. Every overage was in a
file this milestone edited — `agent_loop_factory.rs`, `definition.rs`, `file_agents.rs`, `prompt.rs` —
so the bank records this milestone's comments and absorbs nothing from another workstream.

`AGENTS.md`'s guard counts are re-derived from source rather than incremented by one: `quick` runs
99 guard scripts and CI runs 85, so the omitted set is still 14. The gap between the two figures and
the previously recorded 94/80 is four guards that predate this milestone; both numbers are now the
measured ones.

### 3.3 §15 evidence map

| §15 requirement | Where |
| --- | --- |
| W1's per-site subject table | §1.5, corrected by §2.1 |
| Baseline-red for each new test | §2.1 for the F5 gate, §2.2 for the predicates |
| `check_agent_identity_literals.py --self-test` output | §3.2; both injected defects rejected, plus five non-defect cases |
| Complete `PromptCompilerInput` site list, none defaulted | §2.1 — 3 production and 21 test sites, enumerated by the compiler |
| Removal diff plus a repository-wide search | §2.3; `grep` outside `plans/` returns nothing |
| `verify.sh quick` receipt | §3.2 — labelled local; the tree is uncommitted, so it is identified by this record and the branch, not a commit |

### 3.4 What is not claimed

No live-model receipt exists for this milestone and none is claimed: the change is host-side prompt
assembly and static analysis, and the compiled text is asserted by tests rather than observed against
a provider.

One residual is recorded rather than fixed. `src/tool/disclosure.rs:317` dispatches a disclosure table
on `"verifier"` as a match arm. Rule 1 covers comparisons, not match arms, so the guard does not flag
it — and it is a table keyed by agent identity rather than a property wearing a name. Converting it
needs a decision about what a disclosure *category* is, which is not this milestone's; it is named
here so that a later reader does not mistake silence for clearance.
