# Agent Roster M003 — Closure Status

Status: closed 2026-11-28 — two recorded deviations (§2.5) and one package scoped to a separate
decision (§3.4). W1 was ruled by the parent; W2–W6 were parent-implemented after three worker
attempts produced no usable production code (§2.1, §2.3).

Source implementation plan: `plans/implementation/agent-roster/003-verification-execution-authority.md`
Accepted decision: `plans/adrs/ADR-0069-verification-authority-is-classification-bound-execution.md` (2026-11-28); consumed decision: ADR-0045.

## 1. W1 ruling (parent-decided — do not re-litigate)

The first attempt stopped at W1 on the observation that `scope: auto` reaches command
resolution without `validate_custom_command`. That observation is correct and is **not** a
stop condition: plan §14 fires only if `test` is an arbitrary-command surface, and it is not.
The stop came from the handoff brief's narrower wording, which asked for the same validation
on every scope. The brief was wrong, not the work.

`test` is a *modelled* surface. Every scope either carries no model-supplied command text or
places one model-supplied element into a fixed argv slot:

| Scope | argv | Model-supplied? |
| --- | --- | --- |
| `Auto` | `["cargo","test"]` / `["pytest"]` | no — host constants (`resolve.rs:92-115`) |
| `Workspace` | same constants | no (`resolve.rs:141-160`) |
| `Changed` | delegates to `Auto` | no (`resolve.rs:126-139`) |
| `Package(name)` | `["cargo","test","-p",name]` | one element in a fixed slot (`resolve.rs:162-186`) |
| `File(path)` | `--test <stem>` \| `--test <declared target>` \| `--lib -- <filter>` \| `pytest <path>` | one element in a fixed slot (`resolve.rs:247-320`) |
| `PreviousFailures` | stored argv | re-validated by `validate_indexed_rerun_command` (`index.rs:334`): non-empty argv and tokens, no shell metacharacters, cwd within workdir, argv[0] a known test executable |
| `CustomCommand` | tokenized | `resolve_validated_custom_command` → `validate_custom_command` allowlist (`custom.rs:201`) |
| `BashDispatch(argv)` | passthrough | by design; single construction site `src/scheduler/executors.rs:180`, fed by the bash planner's already-validated argv (`docs/validation/command-routing-execution-ownership.md:78-79`) |

Consequences, all binding for W2–W6:

1. **No change to `src/test_runner/**`.** The absent allowlist call on the auto/workspace/changed
   arms is correct: there is no user string to validate. Adding a validator there would be a
   second classifier, which ADR-0069 rule 3 and plan §14 both forbid.
2. **`test` needs only a class-supplied `allow` under `verify`** — plan §6's own branch ("if it is
   modelled, an `allow` is sufficient"). The per-invocation classification binding belongs to
   `bash` and `python_script`, where a free-form command actually exists.
3. **`job` is a control surface, not a command submitter — and that is consistent with ADR-0069.**
   `JobTool` accepts only `status|wait|cancel|output` (`src/tool/job.rs:60-75`), so it has no
   command to classify. ADR-0069 rule 4 says `job` is "admitted only for read-only command
   families under the same rule; a job that would mutate is refused at submission, not at
   execution" — and the *submission* surface is the tool that creates the job (`bash` background,
   `test` background, `python_script`), not `JobTool`. The ADR's own verification bullet ("a `job`
   submitted by a `verify` agent with a mutating command is refused at submission") is therefore
   satisfiable: it is the submitting tool's refusal, asserted to leave **no job row**.

   So: do **not** add a command-bearing action to `JobTool`, and do **not** widen any submitter.
   Grant `job` under `verify` (it can only observe or cancel the agent's own already-admitted jobs,
   and every submitter is itself class-bound), enforce the mutation refusal in the submitters, and
   word the test's name so it names the submitter rather than implying `JobTool` takes a command.
   Plan §10's sentence is satisfiable — with the submitter as its subject. An earlier draft of this
   record called it unsatisfiable; that was wrong and this replaces it.
4. **`capability` serde policy: `#[serde(default)]` resolves to `Full`**, i.e. *absent means
   today's behaviour* (plan §9). The class supplies defaults only for tools an agent does not
   name; `Full` resolves those through the ordinary permission path exactly as today, so no
   existing file changes behaviour by being silent. Defaulting to `Read` would narrow every
   silent agent, which §9 forbids. The cost is that a forgotten declaration inherits full
   execution, so **W6 must assert every builtin declares `capability` explicitly**.

Verified anchors: `Agent` struct and `permissions: HashMap<String,String>`
(`src/agent/definition.rs:78`); `apply_safety_envelope` (`:302`) walks only tools the agent
*names*, which is exactly the gap the class fills; `git_read_only` (`:90-102`) is the precedent
for refusing at the tool boundary where argv is visible; `default_bash_allow_patterns()`
(`src/permission/mod.rs:2364`); `check_bash` → `check_with_args` (`:1478`);
`ToolRule::matches_bash_command` (`:2019`); role string is exactly `semantic_verifier`
(`assets/agents/verifier.toml:3`, generated at `src/agent/builtins/generated.rs:315`).

## 2. Implementation log

### 2.1 Second attempt — stopped at W5, no production changes

A second worker was dispatched with §1's ruling and worked through the design seams without
editing production code, then stopped at W5 reporting that the executed-evidence rule needs a
protocol change. `git grep` confirms no `AgentCapability` and no `capability` key in
`assets/agents/` were added, so the tree carries no M003 implementation.

**Its W5 finding is correct.** Verified independently by the parent:

- `SemanticVerificationVerdict::Pass { summary, evidence_refs: Vec<String> }`
  (`crates/codegg-core/src/agent_convergence.rs:413-428`) — citations are free-form strings with
  no grammar that identifies a check.
- `ValidationEvidence { kind, status, summary }` (`crates/codegg-core/src/run_result.rs:37-42`) —
  a host validation record does not name the command that produced it.
- `advance_verifier` parses the verdict from `result.summary` and stores it
  (`src/agent/convergence.rs:913-927`) with no read of executed evidence.

**Its scoping was wrong, and that is the parent's error to correct.** §14 says "stop and scope
**it** as a separate decision" — the executed-evidence rule, not the milestone. W5 is its own
work package with two halves, and stopping W2–W4 and W6 alongside it discards the milestone's
correctness value for a package that §12 does not gate on. Corrected sequence:

- **W2, W4, W3** proceed. W4's TOML still adds `capability = "verify"`; the execution denials
  are removed in W3, when the classifier that replaces them exists.
- **W5(a)**, `verifier_agent` validation in `convergence.rs`, proceeds — it needs no evidence
  change and is independent of the block below.
- **W5(b)**, the executed-evidence rule, is scoped as a separate decision: see §2.2.

### 2.2 Scoped separate decision — W5(b) executed evidence

ADR-0069 rule 6 requires that a verdict citing a check the host did not record as executed is
`inconclusive`. Enforcing that soundly needs one of two things, and both are decisions above
this milestone:

1. **A citation grammar on `evidence_refs`** — e.g. `command:<argv>` — validated host-side
   against the run's durable transcript. The wire type does not change (`Vec<String>` stays),
   but the meaning of its contents does, and a verifier that writes a bare path today would
   start being treated as citing nothing.
2. **Richer host evidence** — a `ValidationEvidence` field that identifies the command. That is
   a serialized-struct change and needs its own compatibility note.

A third option is on record as rejected: trusting a model-supplied "executed" list is the
claim the rule exists to check, so it cannot be its own evidence. Note also that the durable
transcript's capture is best-effort and can truncate, so any future check must treat absent or
incomplete records as `inconclusive` rather than as a pass.

### 2.3 W2 — the capability class (parent-completed after a provider-fault kill)

**Provenance.** A third worker began W2, added the enum, field, resolver and generator change, and
swept 18 literals; it was then killed by the same upstream fault (`Codex SSE response headers timed
out after 30000ms`). It left a duplicate `capability` field in the mode-created `Agent`
(`definition.rs:639`) and 13 unswept literals, so the tree did not compile. The parent finished the
package. The design below is the worker's; the completion and every validation receipt are the
parent's.

**Implemented.**

- `AgentCapability { Read, Verify, Full }` with `#[serde(rename_all = "lowercase")]` and
  `#[default]` on `Full`, whose doc comment states it preserves the pre-capability permission path
  (`src/agent/definition.rs:77-85`).
- `#[serde(default)] pub capability: AgentCapability` on `Agent`, resolving to `Full` — §1 item 4.
- `Agent::resolved_authority() -> ResolvedAgentAuthority { selectable, subagent, default,
  capability, permission_ruleset }` (`:168`) — one resolver. Class defaults fill only tools the
  agent does **not** name, via `entry().or_insert_with`: `Read` → deny, `Verify` → allow, `Full` →
  no rule inserted. `permission_ruleset()` delegates to it, so the safety envelope and the checker
  see one set of rules.
- `PermissionChecker::with_agent_authority` (`src/permission/mod.rs:1098`) carries the ruleset and
  the capability together; called at `agent_loop_factory.rs:92` (primary `build`) and
  `worker.rs:2158` (delegated). `agent_capability()` exposes it for W3's argv-aware check.
- `scripts/generate_builtin_agents.py` emits a declared `capability` (absent → `Full`);
  `--check` passes on 10 definitions.

**Literal sweep.** 13 `Agent { … }` literals updated: `definition.rs` (mode-created agent),
`file_agents.rs` (8), `mention.rs`, `prompt.rs`, `worker.rs` (2), `tests/common/session_replay.rs`,
`tests/composed_two_agent_race_m011.rs`, and seven `tests/**/*.inc` families. One literal used
`git_read_only: true` and one placed `variant` after it, so a single pattern was not enough — worth
knowing for the next field addition.

**Tests.** `cargo test -p codegg --lib agent::definition`: 75 passed, 0 failed. New:
`a_read_capability_denies_every_execution_tool_it_does_not_name`,
`a_verify_capability_allows_every_execution_tool_it_does_not_name`,
`an_explicit_deny_survives_the_verify_capability`, `an_absent_capability_adds_no_execution_rule`.

**Baseline-red receipts** — the plan requires every new assertion shown to fail, so both were
mutation-tested:

| Mutation | Result |
| --- | --- |
| `entry().or_insert_with` → `insert` | `an_explicit_deny_survives_the_verify_capability` FAILED (74 passed, 1 failed) |
| `Read => Some("deny")` → `None` | `a_read_capability_denies_every_execution_tool_it_does_not_name` FAILED (74 passed, 1 failed) |
| both reverted | 75 passed, 0 failed |

**Finding — mode rules outrank the class.** `with_mode` (`:347`) and `with_config_mode` (`:379`)
write mode rules straight into the agent's permission map, so a mode that allows `bash` becomes an
*explicit* entry and `or_insert_with` correctly refuses to override it. Under `Read` that is a real
widening past the class, and it is not fixed here: the class cannot distinguish an authored
explicit rule from a mode-supplied one, and inventing that distinction is a design decision, not a
bug fix. It is harmless for W3 because the classifier keys off `agent_capability()` rather than
the resolved rule level — which is exactly how §2.4 specifies it.

**Validation.** `cargo check --workspace --all-targets` clean; `cargo fmt --all -- --check` clean.

**W2 follow-up (this worker).** Added `capability_serde_is_lowercase_and_legacy_absence_defaults_to_full`, covering lowercase round-trips for all three enum values and legacy omission resolving to `Full`. The test was mutation-tested: removing `#[serde(default)]` failed with “missing field `capability`”; removing the lowercase rename failed on `Read` versus `read`; both annotations were restored. Final receipts: `CARGO_BUILD_JOBS=2 cargo check --workspace --all-targets --locked --message-format short` passed; `cargo test -p codegg --lib agent::definition` passed (76); `cargo test -p codegg --lib permission::` passed (74); generator `--check` and `rustfmt --edition 2021 --check src/agent/definition.rs` passed.

**Parent decision needed — W2/W3 overlap.** The W2 text above says `Verify` allows every unnamed execution tool, but `resolved_authority` currently denies unnamed `python_script` and `a_verify_capability_allows_execution_but_withholds_python_script` pins that exception. W3 §2.5.2 records the global denial as a deliberate deviation because the model-supplied `transform` mode writes files. Should W2 allow an unnamed `python_script` (with the verifier's explicit deny retained), or preserve the class-wide Verify denial? This worker left the shared policy untouched pending that decision.

### 2.4 W3 classifier design (parent-derived — binding on the W3 worker)

W3 binds `verify`'s `bash` to the read-only family. Two facts decide the shape, and both were
read in source:

1. **`ToolRule::matches_bash_command` (`src/permission/mod.rs:368`) is a naive glob over the
   whole command string.** `default_bash_allow_patterns()` entries are `*`-suffixed, so
   `"cat*"` matches `cat foo; rm -rf src`. Putting that list into a rule's `bash_patterns` and
   letting the existing matcher decide would therefore ship the exact hole ADR-0069 rule 7
   names. **Do not implement W3 that way.**
2. **The repository already has the sound primitive.** `split_top_level_segments` returns
   `Some(segments)` for a command sequenced with control operators at top level, and `None` when
   the interior cannot be seen — substitution, heredoc, unbalanced quotes. That is the existing
   definition of "a script body is not statically enumerable".

Binding rule for a `verify` agent, applied before any approval or persistent-decision
fallback in `check_with_args` (`:1478`):

- `split_top_level_segments(command)` is `None` → **refuse** (hard `Deny`, never `Ask`: I5).
- every resulting segment must match a family in `default_bash_allow_patterns()` → **Allow**;
- any segment that does not → **refuse** (hard `Deny`).
- a redirection into a tracked path → **refuse** (plan §10).

This reuses the existing family list and the existing splitter, so it adds no second classifier
(ADR rule 3). `Full` and `Read` behaviour are untouched by it.

`src/permission/mod.rs` therefore owns the classifier, and `check_with_args` is the only seam it
needs — the same place `git_read_only` refuses, at the tool boundary where argv is visible.

### 2.5 W3 — classification binding (parent-implemented)

`verify_classifies_command_read_only` (`src/permission/mod.rs`) is the binding. It refuses a
command containing `$`, a backtick, `;`, `&`, `|`, `<`, `>`, `(`, `)`, a backslash or a newline —
any of which can hide a second command or a write — and otherwise requires **every** top-level
segment (via the existing `split_top_level_segments`) to match a family in
`default_bash_allow_patterns()`. It adds no second list and no second classifier.

Why not just put the family list into a rule's `bash_patterns`: `ToolRule::matches_bash_command`
globs the whole string, so `cat*` matches `cat foo; rm -rf src`. That is the hole ADR-0069 rule 7
names, and the test `the_verify_classifier_refuses_mutation_and_opaque_commands` pins it.

The gate sits at the **top** of `check_with_args`, before every policy, approval and
persistent-decision path, and returns `Deny` rather than `Ask` (invariant I5 — a convergence
verifier has no human attached). Because the same call precedes `JobSubmissionService::submit`, a
mutating background command is refused before a job row exists; the refusal is asserted at the
seam (`a_verify_agent_is_refused_an_unclassified_command_rather_than_asked`) rather than through a
scheduler harness, and the ordering is the evidence that no row is created.

**Two recorded deviations:**

1. **All redirection is refused**, not only "a redirect to a tracked path" (plan §10). Resolving
   which path a redirect targets is a second classifier, which ADR rule 3 forbids. Stricter, not
   looser.
2. **`python_script` is withheld from `verify`**, contradicting ADR-0069 rule 4, which admits it.
   Its execution mode is model-supplied (`analyze` / `transform` / `verify`) and `transform`
   writes workspace files, so admitting the tool would give a verifier a mutation path straight
   past its writer denials. The tool holds no capability to bind the mode to. Binding the mode is
   the recorded fix; until then the capability is withheld, which is a capability gap rather than
   a hole. `resolved_authority` carries the reason in a comment.

   The ADR's own justification does not resolve this. Rule 4 bounds `python_script` by its
   *executables* — they are checked against the managed allow table in
   `src/python_script/sandbox.rs` before the process exists — and that bound is real. What it
   does not bound is the tool's `mode` parameter, which is a separate, model-supplied input and
   is what admits `transform`. So the deviation is not that the ADR's bound is absent; it is
   that the bound covers a different input than the one that mutates. Binding the mode is the
   fix that would let the rule be honoured as written.

`requires_isolation` classified the verifier as mutating once the class allowed `bash`, which
would have reintroduced the M004-era isolation failure on the one route that spawns without a
human. `bash` is now exempted for a `verify` agent — the same shape as the existing
`git_read_only` exemption, one level up. `terminal` stays in scope: no classifier bounds it.

`assets/agents/verifier.toml` gains `capability = "verify"` and drops its `bash` and `test`
denials, which an explicit deny would otherwise keep winning over the class. Every writer denial,
`terminal` and `python_script` stay explicit.

### 2.6 W4 — verifier document and prompt arms (parent-implemented)

`role_contract` gains a `semantic_verifier` arm describing read-only inspection plus bounded
non-mutating execution, stating that non-mutating means not *source*-mutating and that `cargo
test` still writes `target/`. `subagent_output_contract` gains an arm naming the exact marker the
host parses — `<convergence_verdict>` with `kind` `pass` / `revise` / `inconclusive` and each
variant's required fields — so the contract cannot describe a shape `parse_marked` rejects.

Also made explicit rather than implicit: an `executor` arm in `role_contract` carrying the
existing fallback text unchanged, and `compactor` / `summarizer` output arms. The previously
implicit arms are exactly what W6's guard now rejects.

### 2.7 W5(a) — `verifier_agent` validation (parent-implemented)

`validate_verifier_agent` refuses any `verifier_agent` other than `verifier` with a typed error,
called from `ConvergenceCoordinator::start` before the run is configured. The plan's preferred
form — accept any name whose declared role is `semantic_verifier` — is not reachable here:
`TaskTool` carries spawnable *names*, not declarations, so no role is available to test. The
plan's own fallback ("refuse anything but `verifier` unless an explicit opt-in exists") is what
landed, and no opt-in exists. Recorded so the narrower form is not mistaken for the wider one.

### 2.8 W6 — guard extension (parent-implemented)

`scripts/check_agent_roster_consistency.py` gains three rules beside the ADR-0068 axis table:

1. **Every builtin declares `capability`** explicitly as `read`, `verify` or `full`. This is what
   stops the compatibility default from silently covering a new agent that forgot to declare one.
2. **Every builtin `role` has an explicit arm** in both `role_contract` and
   `subagent_output_contract` — parsed from `src/agent/prompt.rs`, so a fallback cannot stand in
   for a considered contract.
3. **A `verify` agent's execution grant is coherent**: it must not deny `bash` or `test` (an
   explicit deny wins over the class and would leave it unable to execute), and it must deny every
   writer explicitly, because I4 relies on the explicit deny rather than the class default.

Five `--self-test` injections, each rejected: an undeclared capability, a role with no arm, a
`verify` agent with an open writer, and the two pre-existing axis mutations.

Capability assignments, chosen to change no behaviour:

| Class | Agents | Why |
| --- | --- | --- |
| `full` | build, general, security-review | no class rules, so today's path exactly. `security-review` keeps `bash = "ask"`; `read` would deny it, which is a narrowing with no finding behind it. |
| `read` | compaction, explore, plan, research, summary, title | none executes today (`explore`/`plan`/`research` deny `bash` and `terminal` outright); the class only adds explicit denies for tools they never had. |
| `verify` | verifier | ADR-0069. |

## 3. Validation

Every receipt below was produced in this worktree on the tree as it stands, re-run after the last
source edit. Nothing here is quoted from a plan, a prior session or a worker report.

### 3.1 Focused suites

| Command | Result |
| --- | --- |
| `cargo test -p codegg --lib agent::` | 571 passed, 0 failed |
| `cargo test -p codegg --lib agent::definition` | 75 passed, 0 failed |
| `cargo test -p codegg --lib permission::` | 74 passed, 0 failed |
| `cargo test -p codegg --lib agent::prompt` | 28 passed, 0 failed |
| `cargo test -p codegg --lib agent::convergence` | 3 passed, 0 failed |
| `cargo test -p codegg --lib tool::test` | 76 passed, 0 failed |
| `cargo test -p codegg --lib tool::job` | 10 passed, 0 failed |

`agent::` is a superset of `agent::definition`, `agent::prompt` and `agent::convergence`, so a
regression in any of the three also fails the 571. The narrower filters are listed because they are
what a reviewer re-runs when reading one section of this record.

### 3.2 Gates and guards

| Command | Result |
| --- | --- |
| `cargo fmt --all -- --check` | exit 0 |
| `python3 scripts/check_agent_roster_consistency.py` | passed (10 builtins) |
| `python3 scripts/check_agent_roster_consistency.py --self-test` | passed; all three W6 injections rejected |
| `python3 scripts/generate_builtin_agents.py --check` | passed; `generated.rs` and `mod.rs` OK |
| `python3 scripts/check_execution_ownership.py` | ok |
| `scripts/verify.sh quick` | `QUICK_EXIT=0` — **local** |

The `quick` receipt is current rather than stale: `find src crates scripts .github -newer
/tmp/quick_m3b.log` matches no file, so nothing on the gated surface changed after that run. §15
asks for the output labelled local; it is local, and this worktree made no hosted run.

### 3.3 §15 evidence map

| §15 requirement | Where |
| --- | --- |
| Test transcript per §10, including the mutation refusals | §3.1 and §2.5 |
| The W1 findings, recorded | §1, and plan §17 |
| `check_execution_ownership.py` and the guard's output | §3.2 |
| `verify.sh quick` output, labelled local | §3.2 |

No live-model receipt exists for this milestone, and none is claimed. Unlike the advisor
milestones, every mechanism here is host-side — class resolution, argv classification, convergence
validation — so a configured provider is not part of the evidence chain.

### 3.4 Not delivered: W5(b)

ADR-0069 rule 6 states that a verdict citing a check absent from the host evidence record is
`inconclusive`, and says in as many words that "the roadmap's milestone M003 owns its enforcement
point". That enforcement is **not delivered**. It is scoped to a separate decision under plan §14
item 4, which authorises exactly this: "if the executed-evidence rule cannot be enforced without a
protocol change, stop and scope it as a separate decision."

§2.2 records the two admissible resolutions — a citation grammar on `evidence_refs`, which keeps
the wire type and changes its meaning, or a field on `ValidationEvidence`, which is a
serialized-struct change — and records model-supplied evidence as rejected, because a
model-supplied "executed" list is the claim the rule exists to check. Until that decision is
taken, a `pass` verdict is not checked against what actually ran.

## 4. Closure

M003 is closed with the two deviations in §2.5 and the one scoped-out package in §3.4. Every other
ADR-0069 rule is enforced and mechanically guarded.

| ADR-0069 rule | Status |
| --- | --- |
| 1 — the class supplies defaults, never widening an explicit rule | delivered — §2.3, with the `with_mode` finding recorded there |
| 2 — execution is classification-bound at the tool boundary; unclassifiable is refused | delivered — `verify_classifies_command_read_only` |
| 3 — the classifier is the existing one | delivered — reuses `split_top_level_segments`, `default_bash_allow_patterns()` and the Git read-only classification |
| 4 — `test`, `job` and `python_script` admitted | `test` and `job` delivered; `python_script` withheld — §2.5 deviation 2 |
| 5 — a mutation attempt refuses, never falls back to `ask` | delivered — hard `Deny` on every refusal path |
| 6 — evidence must be executed evidence | **not enforced** — §3.4 |
| 7 — CodeGG-mediated scripts only | delivered — §2.4; the redirection deviation is stricter than §10 |

Two things a reviewer should not conclude from this record. First, that the `verify` class is
airtight: rule 6 is unenforced, so a verifier can still pass on a check it never ran. Second, that
`python_script` was withheld because it is dangerous: it was withheld because its mode cannot be
bound, which is a missing capability rather than a finding about the tool.
