# Closure evidence: agent-findings corrective A004 — Closure Status

Status: **conditionally closed**
Source implementation plan: `plans/implementation/agent-findings-corrective/003-third-report-corrections.md`
Source subsystem roadmap: `plans/subsystems/agent-findings-corrective-addendum.md`
Repository baseline reviewed: `ad4833a69` (branch `feat/auto-20261128-eff72923`)

## 1. Executive finding

The third harness report declared ten findings, of which the owner's own
ranking puts the toolchain plumbing first. Every finding was adjudicated
against the tree before any code was planned: the report was written by a
session whose binary predated the A003 landings, so two of its findings
repeat claims this tree already answers, and two of its mechanisms are
reports with no mechanism.

Four findings **reproduce** and are repaired here, each with a regression
test. One is **partially fixed** and its remaining half is repaired here.
Two are **recorded**, and two are **already fixed** by the preceding pass.

Two reproduced findings are carried, with their evidence, to A005:
**#4** (an `edit` "Did you mean" hint with no similarity threshold) and
**#5** (a `tool_program` expression error reported as a JSON parse
position). Both reproduce; neither was in this pass's work packages, and
neither is a repair this record claims.

## 2. Requirement-to-evidence matrix

| WP | Requirement | Evidence | Status |
|---|---|---|---|
| A | A diff header names the workspace-relative path (#2) | `src/tool/edit.rs::grouped_preview` and `src/tool/apply_patch.rs::generate_diff_preview` pass the workspace root to `src/tool/diff.rs::format_grouped_diff`, as `src/tool/write.rs::generate_diff` already did, and `src/tool/diff.rs::generate_unified_diff` resolves its header the same way. Tests: `the_unified_diff_header_is_relative_to_the_workspace_root`, `the_edit_preview_header_is_relative_to_the_workspace_root`. | Met |
| B | An argument outside its contract is refused (#3) | `src/tool/read.rs::ReadTool::execute` refuses `offset < 1` with a message naming the bound, before the path is resolved. Test: `a_negative_offset_is_refused_before_the_path_is_resolved`. | Met |
| C | An absent resource answers with its own shape (#9) | `src/tool/work_plan.rs::WorkPlanGetTool::execute` answers the success-with-negative envelope (`active:false`, null `plan_id`, empty `items`) instead of a tool error. The rewritten arbiter assertion is quoted verbatim in the closing commit's body. | Met |
| D | One read-only Git predicate (#10d) | `src/tool/git.rs::GitTool::invocation_is_read_only` falls back to `crates/codegg-git/src/operation.rs::subcommand_is_read_only` for the `ManagedGitArgv` fallback, so `rev-parse`, `for-each-ref`, `ls-files` and `cat-file` are read-only under the read-only gate. Test: `a_read_only_agent_may_use_the_four_unmodelled_read_verbs`. | Met |
| E | An environment failure is not a code failure (#1) | `src/test_runner/runner.rs` already inserts a `toolchain-shim` failure whose message says the failure is not a compile error in the code under test, and the summary already says `environment error: …`. Test: `the_shim_summary_names_the_environment_not_the_code`. **No new `FailureClass` variant was added**: that is an `architecture/` contract change this plan does not name, which its own stop condition forbids. | Met, by recording |
| — | The child isolation contract is disclosed (#10a) | The claim is a contract, not a bug: `src/tool/task.rs`'s placement rationale names what a child is isolated from. Recorded with an owner. | Met, by recording |
| — | The delegated-Git repair and the workspace-root disclosure (#10b, #10c) | Already landed by A003 WP-D item 1 and WP-E. | Fixed before this pass |

## 3. Production implementation evidence

One commit carries the four repairs and their six regression tests. The
rest of this record is about what was not changed: no `FailureClass`
variant was added for an environment failure, because the existing
`toolchain-shim` classification already says what the summary says and a
new variant would be a contract change this plan does not name.

## 4. Verification executed

```
cargo test -p codegg --lib --locked
cargo test -p codegg --test agent_loop --locked -- work_plan
cargo test -p codegg-tui --lib --locked
python3 scripts/check_comment_budget.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
cargo fmt --check
```

The closing gate is reported in the repository's dated log entry for this
milestone; the gate named in this record is re-measured on the closing
tree rather than inherited from an earlier commit.

## 5. Invariant review

- A tool result never asserts two contradictory next actions on one
  payload. WP-C is the proof: an absent plan is a value.
- An absent resource is a value, not a failure. WP-C is the proof.
- A read-only Git verb is read-only in every classifier that names it.
  WP-D is the proof.
- No guard was weakened and no test was removed, narrowed or ignored.
- The comment budget was not raised: every touched file was at its
  ceiling, and each added comment was paid for by compressing prose in
  the same file.
- Every lane used an isolated `HOME` under `/private/tmp`.

## 6. Residual claims carried to A005

**#4** — `src/tool/edit.rs::nearest_line_hint` names a "closest" line with
no similarity threshold, so a wrong suggestion reads as a real one.

**#5** — `src/tool/tool_program.rs` surfaces `internal error: expected
value at line 1 column 1` from the expression compiler instead of the
compiler's own reason.

Both are work packages WP-C in A005. This record does not claim them.

## 7. Source verification

2026-12-07 — the ten verdicts, the four repairs, the six regression tests
and the two residuals were checked on this tree. The adjudication's
authority is `plans/implementation/agent-findings-corrective/003-third-report-corrections.md`
§1, and the report itself is `agentfindings.md` (git-ignored, never
committed).
