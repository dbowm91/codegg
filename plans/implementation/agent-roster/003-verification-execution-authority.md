# Agent Roster Milestone 003 — Verification Execution Authority

Status: in progress — M001 closed 2026-11-28; W1 ruled 2026-11-28 (§17)
Repository baseline: `77f32ebed`

Source roadmap: `plans/subsystems/agent-roster-roadmap.md` §7 (M003)
Long-term requirements:
- `plans/000-long-term-specification.md` §4.2 (Explicit ownership)
- `plans/000-long-term-specification.md` §27 (Security requirements)
- `plans/001-terminology-and-domain-model.md` §7 (Agent terms)

Applicable ADRs:
- `plans/adrs/ADR-0069-verification-authority-is-classification-bound-execution.md` (accepted 2026-11-28)
- `plans/adrs/ADR-0045-command-syntax-and-execution-authority.md` (consumed)
- `plans/adrs/ADR-0040-evidence-based-agent-recovery-termination.md` (boundary preserved)

Primary class: **capability**, with an invariant half

## 1. Objective

Give a verifying agent the ability to execute the checks it verifies, bounded by
the existing read-only command classification, and make the verifier's prompt and
its convergence override tell the truth about what it is.

## 2. Why this milestone is ready

The classification already exists and is already used for exactly this shape of
problem:

- `default_bash_allow_patterns()` (`src/permission/mod.rs`) enumerates the
  read-only command families — build, check, test, bench, clippy, fmt, doc,
  metadata, tree, audit, and read-only filesystem queries.
- `git_read_only` (`src/agent/definition.rs`) grants one tool for its
  read-only invocations only, refusing the rest **at the tool boundary**, and
  documents why per-tool `allow` cannot express that.
- `apply_safety_envelope` already computes a most-restrictive intersection and
  applies hard denials last, so a class-supplied default has a defined place.

## 3. Current implementation evidence

- `assets/agents/verifier.toml` denies `bash`, `test`, `git`,
  `python_script`, `commit`, `task`, `question`, `test`,
  `repo_fetch`, `research`, `webfetch`, `websearch`, every writer, and all
  three `goal_` tools. It allows `read`, `grep`, `glob`, `list`,
  `diff`, `lsp` and `evidence_bundle`.
- Its own comments record that earlier `python` and `permission` entries
  "denied nothing and read as though it did" — the file's author already cared
  about a deny list that lies.
- `src/agent/prompt.rs` `role_contract` has arms for nine roles and no arm for
  `semantic_verifier`, so the verifier receives the fallback: "You are an
  implementation agent. Inspect relevant files, make targeted changes…".
  `subagent_output_contract` likewise falls through to the generic executor
  contract.
- `src/agent/convergence.rs` declares `const VERIFIER_AGENT: &str = "verifier"`,
  applies an additional Rust-side deny ceiling, and accepts a free-form
  `verifier_agent` from tool input with no validation.
- The `test` tool exists (`src/tool/test.rs`) and the `job` tool exists
  (`src/tool/job.rs`); both are denied to the verifier today.

## 4. Invariants that must not regress

- **I4** — a class supplies defaults and never widens an explicit `deny`.
- **I5** — an unclassifiable execution request under a non-`full` class is
  refused. It is never converted to `ask`: a convergence verifier has no human
  attached, so `ask` would park on an answer that never arrives.
- The verifier remains unable to mutate source, stage, commit, push, or spawn.
- A verdict that cites a check the host did not record as executed is
  `inconclusive`, not `pass`.
- `explore` stays at `read`: it gains nothing here.

## 5. Scope

**In:** the `capability` field; its resolution; the classification binding for
`test`, `bash`, `job` and `python_script`; the verifier's TOML; the
`semantic_verifier` contract arms; `verifier_agent` validation; the
executed-evidence rule.

**Out:** a new or forked command classifier; a new permission level; widening
`explore`; changing what the research or security coordinators do; lifting the
verifier's deny on `research`/`websearch`/`webfetch` (network evidence
gathering is not verification of a producer's result).

## 6. Required production changes

**Declaration (`src/agent/definition.rs`).** Add `capability: AgentCapability`
(`Read` | `Verify` | `Full`), `#[serde(default)]` to `Read` or to
"absent means today's behaviour" — choose and record which, because the two
differ for every existing agent. Resolve it with the axes so one function answers
"what may this agent do".

**Resolution (`src/permission/mod.rs` or the envelope path).** For a tool the
agent does not name, a `verify` agent resolves to the config/session level only
for the read-only surface; for the execution tools it resolves to a
classification-bound `allow`. An explicit `deny` still wins because
`apply_safety_envelope` applies the most restrictive rule and hard denials last.

**Classification binding.** Bind `bash` and `job` to the read-only family via
`default_bash_allow_patterns()`. The refusal must happen where the argv is
visible — the same seam `git_read_only` uses. A command the classifier cannot
place is refused. Do not read the pattern list into a second copy.

**`test` tool.** Establish first whether `test` can execute arbitrary commands
or only a modelled test invocation. If it can run arbitrary commands, it is an
execution surface and needs the same binding; if it is modelled, an `allow` is
sufficient. Record the answer — the plan does not assume it.

**`python_script`.** A verifier that can run only cargo families verifies only
Rust projects. Bind `python_script` under `verify` to the tool's own managed
executable allow rules and scheduler admission (`src/python_script/sandbox.rs`),
refusing an executable the rules do not place — the same shape as `bash`, at a
narrower surface. It is not a general script escape hatch: an arbitrary
`bash script.sh` stays refused (ADR-0069 rule 7), and that refusal is the
documented limit rather than a defect to work around.

**Verifier document.** Add `capability = "verify"` to
`assets/agents/verifier.toml` and remove the now-redundant execution denials
**only** where the class supplies them; keep every writer denial explicit, because
an explicit deny is the control I4 relies on.

**Prompt (`src/agent/prompt.rs`).** Add a `semantic_verifier` arm to
`role_contract` and to `subagent_output_contract` describing read-only
inspection plus bounded non-mutating execution and the verdict JSON. The existing
`test_role_contract_unknown_role_defaults_to_executor` stays valid (it tests a
different string) — do not delete it to make room.

**Convergence (`src/agent/convergence.rs`).** Validate `verifier_agent`:
accept only a name whose declared role is `semantic_verifier`, or refuse
anything but `verifier` unless an explicit opt-in exists. The additional deny
ceiling stays as defense in depth.

**Executed evidence.** `assemble_verifier_evidence` and the verdict path must
carry which commands actually ran. A verdict citing an unexecuted check is
`inconclusive`.

**Execution ownership.** `job` becomes reachable by the verifier; add the
disposition to `docs/execution-ownership.toml` in the same change and run
`scripts/check_execution_ownership.py`.

## 7. Ordered work packages

**W1 — read before build.** Determine `test`'s execution shape and the exact
seam where `bash` classification is decided for a non-`full` agent. Record
both. If `test` is an arbitrary-command surface, widen the plan's binding step
before writing code.

**W2 — capability field and resolution.** Field, serde policy, resolver, envelope
integration. *Acceptance:* a `read` agent is refused execution entirely; a
`full` agent is unchanged; an explicit deny wins under `verify`.

**W3 — classification binding.** `bash` and `job` under `verify`.
*Acceptance:* every family in `default_bash_allow_patterns()` runs; a mutating
command is refused; a `job` carrying a mutating command is refused at
submission.

**W4 — verifier document and prompts.** TOML, both contract arms, and a test
asserting the resolved prompt no longer contains the implementation-agent
sentence.

**W5 — convergence validation and executed evidence.** Reject a non-verifier name;
make an unexecuted-citation verdict `inconclusive`.

**W6 — guard and docs.** Extend the roster guard to assert every builtin `role`
has an explicit arm, and that a `verify` agent's execution grant is exactly the
classified set.

## 8. Failure, cancellation, restart, contention semantics

- A refused execution is a tool error inside the child; it must not fail the run.
  A verifier that tries a mutating command and is refused should be able to
  continue and report `inconclusive`.
- A `job` refused at submission creates no job row.
- Cancellation of a verification run cancels only that run; a job it submitted is
  owned by the scheduler and follows its own semantics — state which, do not
  assume.
- Restart: nothing new is persisted; the class is a file property.

## 9. Compatibility and migration

- `capability` is optional. Absent, behaviour is what it is today — the plan must
  state which of the two serde defaults it chose and test it.
- `verifier` moves from an implicit read-only posture to `verify`. That is a
  widening and the reason the mutation-refusal tests are the closure gate.
- No protocol, storage or wire change.

## 10. Required tests

- A `verify` agent runs each `default_bash_allow_patterns()` family and is
  refused `rm -rf`, a redirect to a tracked path, and an unclassifiable command.
- An explicit `deny` on `bash` keeps it denied under `verify`.
- A `read` agent is refused `test`, `bash` and `job`.
- A `job` with a mutating command is refused at submission and creates no row.
- A `verify` agent runs a managed `python_script` whose executable the allow
  rules place, and is refused one they do not.
- A `read` agent is refused `python_script`.
- An arbitrary `bash script.sh` is refused for a `verify` agent, so the ADR's
  rule 7 limit is pinned by a test rather than left to prose.
- The verifier's resolved prompt contains a verifier role contract and does not
  contain "implementation agent".
- `converge` with a non-verifier `verifier_agent` is refused.
- A verdict citing an unexecuted check is `inconclusive`.
- `check_execution_ownership.py` passes with the new disposition.

## 11. Required verification commands

```bash
cargo test -p codegg --lib permission::
cargo test -p codegg --lib agent::prompt
cargo test -p codegg --lib agent::convergence
cargo test -p codegg --lib tool::test
cargo test -p codegg --lib tool::job
python3 scripts/check_execution_ownership.py
python3 scripts/check_agent_roster_consistency.py
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/agent.md` — the capability class and its three values.
- `architecture/permission.md` — that a class supplies defaults and never
  widens an explicit deny.
- `docs/execution-ownership.toml` — the `job` disposition.
- The verifier's own description in `verifier.toml` if it changes.

## 13. Acceptance criteria

1. A verifier can run `cargo test`, `cargo clippy` and a bounded verification
   script, and cannot delete, write, stage or commit.
2. An unclassifiable command is refused, not asked.
3. The verifier's resolved system prompt describes verification, not
   implementation.
4. `converge` cannot be pointed at an agent that will not emit a verdict.
5. `explore` is unchanged.

## 14. Stop conditions

- If `test` turns out to be an arbitrary-command surface, stop and rewrite W3
  before implementing — the plan's binding step changes shape.
- If the classification cannot be reached from the tool boundary without a second
  classifier, stop: that contradicts ADR-0069 rule 3.
- If making `job` reachable requires bypassing
  `docs/execution-ownership.toml`, stop and report the owner.
- If the executed-evidence rule cannot be enforced without a protocol change, stop
  and scope it as a separate decision.

## 15. Closure evidence required

- Test transcript per §10, including the mutation refusals.
- The W1 findings, recorded.
- `check_execution_ownership.py` and the guard's output.
- `verify.sh quick` output, labelled local.

## 16. Handoff notes

- ADR-0069 must be accepted. Do not widen `verifier` on a proposed decision.
- "Non-mutating" means not source-mutating. `cargo test` writes `target/`;
  say so wherever the class is described, or a reviewer will read `verify` as
  stronger than it is.
- The verifier is spawned by host orchestration with no human attached. Any
  design that routes a refusal through a permission dialog is wrong here.
- Serialize against M001: both add a field to the `[agent]` table.

## 17. W1 rulings (2026-11-28)

Recorded here so this plan does not keep asserting a question that is now answered. Full text and
source table: `plans/closure/agent-roster/003-status.md` §1.

1. **`test` is a modelled surface, not an arbitrary-command surface.** §14's first stop condition
   therefore does not fire. `auto`/`workspace`/`changed` emit host-constant argv; `package` and
   `file` place one model-supplied element in a fixed argv slot; `previous-failures` re-validates
   through `validate_indexed_rerun_command`; only `custom` carries an allowlisted user string.
   The absent `validate_custom_command` call on the auto arms is correct, and §6's "if it is
   modelled, an `allow` is sufficient" is the branch that applies. No file under
   `src/test_runner/**` changes — a validator there would be the second classifier §14 and
   ADR-0069 rule 3 forbid.
2. **§6's "Bind `bash` and `job` to the read-only family" overstates `job`.** `JobTool` accepts
   only `status|wait|cancel|output`, so there is no command to classify at that tool. ADR-0069
   rule 4 is still satisfied: `job` is admitted under the same rule, and the refusal-at-submission
   point for a mutating job is the *submitting* tool (`bash`, `test`, `python_script`). §10's
   "a `job` with a mutating command is refused at submission and creates no row" is satisfiable
   with the submitter as its subject, and that is how it is tested.
3. **`capability`'s serde default resolves to `Full`** — absent means today's behaviour, as §9
   requires. The class fills only tools an agent does not name, and `Full` routes those through the
   ordinary permission path exactly as today; `Read` would narrow every silent agent. Because a
   forgotten declaration then inherits full execution, W6 asserts every builtin declares
   `capability` explicitly.
4. **`docs/execution-ownership.toml` needs no new `job` disposition.** `src/tool/job.rs` already
   carries a site (owner `scheduler`, "status/wait/cancel/output adapter … no new execution
   owner"). Verify it; do not duplicate it. `src/python_script/tool.rs` is likewise already
   recorded.
