# Agent-findings corrective pass (A004)

Status: **active**. Registered 2026-12-07.
Repository baseline: `ad4833a69` on `feat/auto-20261128-eff72923`.

Source record: `agentfindings.md` in this worktree (git-ignored, never committed),
24 375 bytes, written 2026-12-07 by the harness session itself on
`opencode_go/deepseek-v4.1-flash` at `max` reasoning, given the owner's
verbatim acceptance prompt from the acceptance document. It is the **third**
report; it declares ten findings, of which the owner's own ranking puts the
toolchain plumbing first.

Prior passes: `plans/implementation/agent-findings-corrective/001-p0-p3-corrections.md`
(A002), `plans/implementation/agent-findings-corrective/002-second-report-reproduced-defects.md`
(A003).

Applicable contracts: `architecture/tool.md` (result envelope),
`architecture/agent.md` (delegation), `architecture/git.md` (read-only
classification), `architecture/security.md` (sandbox profile and deny paths).

## 0. What this pass corrects about the report

The report is evidence about the binary it ran on, which is this tree's
`ad4833a69`, so its measurements are usable. Two of its findings are
mechanism reports with no mechanism: the toolchain plumbing (#1) and the child
isolation contract (#10a). Both are recorded here as **findings with a named
owner**, and the part that is a contract violation is fixed here.

The report also repeats two claims that this tree already answers, and they are
adjudicated rather than re-fixed:

- #10b (a delegated child cannot answer an approval prompt) was already
  repaired by A003 WP-D item 1, in `src/permission/mod.rs` and
  `src/agent/tool_batch.rs`: a delegated Git read is judged by its whole
  argv and needs no decision. The report's `git rev-parse` refusal (#10d) is
  the residue of that repair and is fixed here (WP-D).
- #1's *typed* half is fixed here (WP-E): an environment failure is not
  reported as a code failure.

## 1. Adjudication of the third report (baseline `ad4833a69`)

| # | Report claim | Verdict | Evidence (path + symbol) |
|---|---|---|---|
| 1 | `test`/`verify` are unusable; the sandboxed `HOME` hides the Rust toolchain | **PARTIALLY FIXED** - the toolchain is not resolvable under a redirected `HOME`, and the run's own remediation text (`rustup which cargo`) cannot run either. The *reporting* is the defect: `src/test_runner/runner.rs` classifies the failure as a code failure. | `src/test_runner/runner.rs::resolve_cargo_binary`, `src/test_runner/runner.rs::run_scheduled_test`; the observed output was `Failure class: spawn_error` with `environment error: dispatched \`cargo\` resolved to a rustup shim`. |
| 2 | Path redaction corrupts unified-diff headers (`--- a<workspace>/x`) | **REPRODUCES** | `src/tool/edit.rs::grouped_preview` calls `src/tool/diff.rs::format_grouped_diff` with `None` as the workspace root, so the header is built from the absolute path; the transcript redaction then rewrites the absolute root to `<workspace>` and eats the separator. `src/tool/write.rs::generate_diff` passes the root and is correct. |
| 3 | `read` accepts a negative `offset` and silently clamps it | **REPRODUCES** | `src/tool/read.rs::ReadTool::execute` clamps a negative offset to the file start. |
| 4 | `edit` emits a false "Did you mean" hint when nothing matches | **REPRODUCES** | `src/tool/edit.rs::nearest_line_hint` names a "closest" line with no similarity threshold. |
| 5 | `tool_program` reports an unsupported expression as an opaque JSON parse error | **REPRODUCES** | `src/tool/tool_program.rs` surfaces `internal error: expected value at line 1 column 1` from the expression compiler. |
| 6 | The bash path guard is advisory and conflates read scope with write scope | **RECORDED** - the asymmetry is by design (`architecture/security.md`); the wording is the defect and is a documentation change, not a code change. | `crates/codegg-sandbox/src/lib.rs::sandbox_profile_for_mode`, `src/tool/bash.rs::description`. |
| 7 | `job status` returns only `job completed` | **RECORDED** - the exit code, duration and workdir are in the completion notice, and `job status` is a liveness probe. | `src/tool/task.rs` job actions. |
| 8 | The deterministic tier is solid; two nits | **RECORDED** - no false positives were found; the nits are cosmetic. | `src/tool/deterministic.rs`. |
| 9 | The "nothing configured" empty state has two shapes | **REPRODUCES** | `src/tool/work_plan.rs` answers a missing plan with a tool error while `goal_get` answers `{"active": false}`. |
| 10 | The subagent surface: five defects | **PARTLY FIXED** - (a) the isolation claim is a documentation defect and is fixed here; (b) is A003 WP-D item 1, already landed; (c) is a roster change, recorded; (d) **REPRODUCES** and is fixed here; (e) is A003 WP-E, already landed; (f) is recorded. | `src/tool/task.rs` placement rationale, `src/tool/git.rs::GitTool::invocation_is_read_only`, `crates/codegg-git/src/operation.rs::READ_ONLY_SUBCOMMANDS`. |

## 2. Objective

Repair the reproduced defects, so that a diff header is a header an agent can
parse, an argument outside its contract is refused instead of absorbed, an
absent resource answers with its own shape instead of an error, and a
read-only Git verb is read-only everywhere it is classified.

## 3. Invariants that must not regress

- A tool result never asserts two contradictory next actions on one payload.
- A fact is carried once per result.
- An absent resource is a value, not a failure.
- A read-only Git verb is read-only in every classifier that names it.
- A tool's description states what it does, not what a different mode does.
- No guard is weakened and no test is removed, narrowed or ignored to make a
  package land.

## 4. Work packages

### WP-A — A diff header names the workspace-relative path (#2)

Changes:

- `src/tool/edit.rs::grouped_preview` and `src/tool/apply_patch.rs::generate_diff_preview`
  take the workspace root and pass it to `src/tool/diff.rs::format_grouped_diff`,
  as `src/tool/write.rs::generate_diff` already does. The header becomes
  `--- a/.harnesstest/a.txt`, so the transcript redaction never sees an
  absolute path in a header and the separator survives.
- `src/tool/diff.rs::generate_unified_diff` resolves its header path the same
  way.

Acceptance evidence: a test asserting the `edit` header is
`--- a/<relative path>` with the root known, and a test asserting the
`write` header is unchanged.

### WP-B — An argument outside its contract is refused (#3)

Changes:

- `src/tool/read.rs::ReadTool::execute` refuses a negative `offset` with a
  typed argument error naming the bound, mirroring the out-of-range message it
  already gives.

Acceptance evidence: a test asserting the refusal for `offset: -5` and that
the file is not read.

### WP-C — An absent resource answers with its own shape (#9)

Changes:

- `src/tool/work_plan.rs` answers `work_plan_get` with the
  success-with-negative envelope (`active: false`, an empty item list and the
  same hint `goal_get` gives), instead of a tool error.

Acceptance evidence: a test asserting the envelope and that no error is
returned.

### WP-D — One read-only Git predicate (#10d)

Changes:

- `src/tool/git.rs::GitTool::invocation_is_read_only` falls back to
  `crates/codegg-git/src/operation.rs::subcommand_is_read_only` when the
  typed parse does not model the subcommand, so `rev-parse`,
  `for-each-ref`, `ls-files` and `cat-file` are read-only in the
  restricted profile as they are in the typed risk set.

Acceptance evidence: a test asserting the four verbs are read-only under the
read-only-only gate.

### WP-E — An environment failure is not a code failure (#1)

Changes:

- `src/test_runner/runner.rs` classifies a toolchain that cannot be resolved
  as an environment failure whose next action names the environment, not the
  code under test.

Acceptance evidence: a test asserting the classification and the next action.

## 5. Required verification

```bash
cargo test -p codegg --lib --locked
cargo test -p codegg-tui --lib --locked
python3 scripts/check_comment_budget.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
cargo fmt --check
scripts/verify.sh full
```

## 6. Acceptance criteria

- Every one of the ten findings has a verdict on this tree, and each reproduced
  one has a regression test.
- A diff header parses; a negative offset is refused; an absent plan answers;
  `git rev-parse` is read-only under a restricted profile.
- No comment-budget ceiling is raised, no guard weakened, no test removed.
- `scripts/verify.sh full` green on the closing commit.

## 7. Stop conditions

- A package needs a contract change in `architecture/` that this plan does not
  name.
- A fix would require weakening a guard or narrowing a test.
- A fix would raise a comment-budget ceiling.

## 8. Closure evidence required

- A dated block per package in `plans/closure/agent-findings-corrective/003-status.md`
  naming the commit and the test that proves the fix.
- The ten verdicts recorded, with the binary and the commit that settled them.
- The registry row moved to `closing`, then `closed`, with the gate result.

## 9. Handoff notes

- The report's ranking is sound and its mechanisms are not: #1 names a
  symptom, not a cause, and #10a names a contract, not a bug.
- The comment budget is a hard ratchet with one word of global headroom on
  this tree. Every comment added by this pass is paid for by compressing
  prose in the same file.
