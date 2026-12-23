# ADR-0069: Verification Authority Is Classification-Bound Execution

Status: accepted

Date: 2026-11-28

Decision owners: project maintainers

Related specification sections:

- `plans/000-long-term-specification.md` §4.2 (Explicit ownership)
- `plans/000-long-term-specification.md` §27 (Security requirements)
- `plans/001-terminology-and-domain-model.md` §7 (Agent terms)

Affected subsystem roadmap:

- `plans/subsystems/agent-roster-roadmap.md` (milestone M003)

Related ADRs:

- `plans/adrs/ADR-0045-command-syntax-and-execution-authority.md` (accepted) —
  owns how a command is classified and executed. This ADR consumes that
  classification; it does not add a second one.
- `plans/adrs/ADR-0017-human-shell-promotion-admission.md` (accepted) — owns
  promotion of a shell command to human execution. Unchanged.
- `plans/adrs/ADR-0040-evidence-based-agent-recovery-termination.md` (accepted) —
  owns evidence-based termination. A verifier's evidence must remain evidence,
  not a new authority.
- `plans/adrs/ADR-0068-agent-roster-axes-are-declared-and-enforced.md`
  (proposed) — decides that `verifier` is spawnable. This ADR decides what it may
  do once running.

## Context

`assets/agents/verifier.toml` denies, among others, `bash`, `test`, `git`,
`python_script`, `repo_fetch`, `research`, `webfetch` and `websearch`, and
allows only `read`, `grep`, `glob`, `list`, `diff`, `lsp` and
`evidence_bundle`. Its declared purpose is *"Independent, read-only semantic
verification of a producer result."*

That posture cannot verify anything that has to be **run**. A verifier that
cannot execute the test suite can only read the producer's claim that the tests
pass, which is exactly the claim it exists to check. The same applies to a
verification script that automates a check across many files, and to a test job
that must be submitted rather than executed inline.

The repository already contains the mechanism this needs, twice:

- `git_read_only` (`src/agent/definition.rs`) grants `git` for inspection only:
  every invocation the Git layer does not classify read-only is refused **at the
  tool boundary**, which can see the argv and therefore separates `branch` from
  `branch -d`.
- `default_bash_allow_patterns()` (`src/permission/mod.rs`) names the command
  families that are read-only and non-destructive — build, check, test, bench,
  clippy, fmt, doc, metadata, tree, audit, plus read-only filesystem queries —
  and allows them without confirmation.

What does not exist is a way to say "this agent may execute, but only what is
classified non-mutating". Today the choice is per-tool `allow`/`ask`/`deny`,
and `allow` on `bash` would grant `rm -rf`.

## Decision drivers

- A verifier must be able to execute a check to verify it.
- Verification must not become a mutation path. A verifier that can write is not
  a verifier.
- The classification already exists; a second, verifier-specific allowlist would
  drift from it.
- Any widening must be visible in a diff of one file, not inferred from tool
  availability.

## Considered options

### Option A — Grant `bash` and `test` outright

Benefits: one-line change; the verifier can run anything. Costs: the verifier
becomes a writer with a different system prompt. Failure mode: a verifier asked
to "verify" a cleanup task deletes files and reports success.

### Option B — Grant `test` only

Benefits: narrowest widening; covers the common case. Costs: cannot run a
verification script (`python_script`), cannot submit a bounded job, cannot run
`cargo clippy` or `cargo fmt --check` as an independent check. Failure mode: the
verifier reads test *output the producer supplied* for anything the `test` tool
does not model.

### Option C — A declared capability class whose execution is classification-bound (chosen)

## Decision

An agent declares a **capability class** in addition to its per-tool permission
map:

```toml
[agent]
capability = "read" | "verify" | "full"
```

- `read` — no execution, no mutation. `explore` keeps this class.
- `verify` — read plus **non-mutating execution**: `test`, `python_script`
  (CodeGG's managed script runner, bounded by its own executable allow rules and
  scheduler admission), and a bounded shell surface (`bash`, `job`) restricted
  to commands the existing classifier places in the read-only family.
  `verifier` takes this class.
- `full` — the config/session default applies to every tool. `build` and
  `general` take this class.

Rules:

1. **The class supplies defaults; it never widens an explicit rule.** An explicit
   `deny` in `[agent.permissions]` still wins. `verify` therefore cannot
   grant a tool the agent denies, and a `deny` on `bash` keeps it denied.
2. **Execution under `verify` is classification-bound at the tool boundary**,
   following the `git_read_only` precedent. The tool sees the argv, classifies
   it, and refuses what it cannot classify read-only. An unclassifiable command
   is **refused**, never allowed by fallback.
3. **The classifier is the existing one.** `verify` reuses
   `default_bash_allow_patterns()` and the Git read-only classification. It does
   not introduce a verifier-specific list.
4. **`test`, `job` and `python_script` are included deliberately.** A verifier
   that cannot run the suite cannot verify it, and a verifier that can verify only
   Rust-shaped projects does not verify the repository it was pointed at.
   `job` is admitted only for read-only command families under the same rule; a
   job that would mutate is refused at submission, not at execution.
   `python_script` is admitted because it is the one script surface CodeGG
   mediates: its executables are checked against a managed allow rule table
   (`src/python_script/sandbox.rs`) before the process exists, so the bound is
   older than this class and is not restated by it.
5. **A mutation attempt is a refusal, not a fallback to `ask`.** The verifier is
   normally spawned by host orchestration with no human attached
   (`src/agent/convergence.rs`), so an `ask` would park on a human answer that
   never arrives. Under `verify`, an unclassifiable command therefore denies.
6. **Evidence must be executed evidence.** A convergence verdict that cites a
   check not present in the host evidence record is `inconclusive`, not `pass`.
   This ADR states the rule; the roadmap's milestone M003 owns its enforcement
   point.
7. **`verify` runs CodeGG-mediated scripts, not arbitrary ones.** A shell script
   passed to `bash` stays refused unless its command family classifies
   read-only, because a script body is not statically enumerable — the same
   reason the restricted process profile refuses rather than contains. A project
   whose check is `bash scripts/verify.sh` is therefore not verifiable under
   `verify` until that invocation has a classified family; adding one is a
   recorded change to the classifier, never a widening of this class.

## Consequences

**Positive.** The verifier can do the job its name claims. The widening is one
declared class plus reuse of an existing classifier, so the diff a reviewer reads
is small and the classification stays single-sourced. `read` stays available for
agents that genuinely must not execute.

**Negative.** `verify` is a third execution posture and must be tested against
the classifier's edges; `cargo test` is read-only in intent but writes to
`target/`, so "non-mutating" means "not source-mutating", not "writes nothing".
That distinction must be stated wherever the class is described, or a reviewer
will read `verify` as stronger than it is. The third limit is coverage rather
than authority: a project whose check command has no classified family cannot be
verified under `verify`, and it gets a visible refusal instead of a silent pass.
That limit is stated in rule 7 because it is the one a reviewer would otherwise
meet as a surprise.

**Neutral.** `full` is what `build` and `general` effectively have today; naming
it makes the current behaviour explicit rather than changing it.

## Compatibility and migration

- `capability` is additive and optional. Absent, an agent keeps its current
  behaviour: the per-tool map plus config defaults.
- `verifier` moves from its current implicit `read` to `verify`. That is a
  widening, and the milestone that lands it must add a regression test proving
  the mutation refusal still holds.
- No storage or protocol change. The class is a file-declared property, like
  `git_read_only`.

## Security and reliability implications

- The failure mode this decision must not have is a verifier that can write. The
  classification boundary is the control; an unclassifiable command refuses.
- Because a convergence verifier runs without a human, `ask` is not an available
  answer. Anything the classifier cannot place is denied.
- `job` submission is an authority boundary of its own
  (`architecture/execution-ownership.toml`). Admitting it under `verify` must
  add the verifier to that manifest's disposition, not bypass it.
- `python_script` is a process surface **and** a job submitter
  (`PythonScriptTool::with_scheduler`), so admitting it takes the same
  execution-ownership disposition `job` does. Its managed executable allow rules
  are what replaces a shell command's classification as the bound.

## Verification

- A test asserts a `verify` agent may run each family in
  `default_bash_allow_patterns()` and is refused for a mutating command.
- A test asserts an explicit `deny` still wins under `verify`.
- A test asserts a `read` agent is refused `test`, `bash` and
  `python_script` entirely.
- A test asserts a `verify` agent runs a managed `python_script` whose
  executable the allow rules place, and is refused one they do not.
- A test asserts an arbitrary `bash script.sh` is refused for a `verify` agent,
  so rule 7's limit is pinned by a test rather than left to prose.
- A test asserts a `job` submitted by a `verify` agent with a mutating command
  is refused at submission.
- A convergence test asserts a verdict citing unexecuted evidence is
  `inconclusive`.

## Supersession

None. This ADR refines the existing permission model rather than replacing it.
`git_read_only` remains its own narrower grant; consolidating it into the
capability class is a later decision, not part of this one.
