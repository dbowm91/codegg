# Closure evidence: agent-findings corrective A003 — Closure Status

Status: **conditionally closed**
Source implementation plan: `plans/implementation/agent-findings-corrective/002-second-report-reproduced-defects.md`
Source subsystem roadmap: `plans/subsystems/agent-findings-corrective-addendum.md`
Repository baseline reviewed: `77a824562` (branch `feat/auto-20261128-eff72923`)
Implementation commits: `a5b0abf6e`, `2f7dc8acf`, `ccdfecf8d`, `9a09af4a6`, `375edae16`, `f49298720`, `50f1b103c`

## 1. Executive finding

The second harness report declared seventeen claims. Every one was
re-adjudicated against the tree before any code was planned, because the
report was written by a session whose binary predated several landings.
The adjudication is the authority for this pass; the report is evidence
about an older binary and is cited that way.

Six claims **reproduced**, four were **partial**, three were **already
fixed**, and four could not be determined from source at all. The six
reproduced claims are repaired, each with a regression test that fails
before its fix. The four undetermined claims were settled by a bounded
live probe on the current binary, which recorded one line per claim.

Two claims remain open and are carried, with their evidence, to A005:
**S11.2** (a `read` of binary input names no remedy) and **S11.8**
(`.codegg/` retention). Both reproduce; neither was in this pass's work
packages, and neither is a repair this record claims.

## 2. Requirement-to-evidence matrix

| WP | Requirement | Evidence | Status |
|---|---|---|---|
| A | One envelope names one next action (S8, S12) | `src/context/projection.rs::project_tool_output` emits the `context_read` headline only for a truncated payload, and `src/tool/task.rs::format_durable_task_get` carries the recorded payload once, as `recorded_result`. Commit `a5b0abf6e`; the rewritten assertions are quoted in that commit's body. | Met |
| B | A judgement is not a failure; a summary is one line (S11.1, S4.2) | `src/tool/deterministic.rs::apply_validate_json_invalid_fix` keeps `ok:true` and carries `valid:false`, and `src/tool/test.rs::run_scheduled_test` makes the marker's `summary` one line. Commit `2f7dc8acf`. | Met |
| C | A truncation can be continued; a board can be read (S11.3, S11.4) | `src/tool/list.rs` carries the `glob` paging contract, and `src/tool/task.rs` answers `mine_only` without a `group_id`. Commit `ccdfecf8d`. | Met |
| D | A delegated surface that can do the work (S5, S6, S7) | A child's read-only Git call is judged by its whole argv (`src/agent/tool_batch.rs`, `src/permission/mod.rs`), an aborted response carries the `peer_fenced_response_aborted` durable field, and the recorded payload owns the answer so the tail does not repeat it. Commits `9a09af4a6` and `50f1b103c`; the tail's rewritten assertion is quoted verbatim in that commit's body. | Met |
| E | Disclosure that cannot masquerade as corruption (S9, S3) | `src/tool/bash.rs::description` states the sandboxed profile's policy and names the mode that installs none; the workspace root is disclosed once per session; the Tool Program help is narrowed to the manifest refusal. Commits `375edae16` and `f49298720`. | Met |
| F | The four undetermined claims are settled on this binary (S11.2, S11.5, S11.8, S7) | A bounded live probe on the current binary, with the commit and the binary hash recorded: `read` on binary input **reproduces**; `python_script`'s import policy is **refuted** (no import policy exists, and a missing module surfaces as a runtime `ModuleNotFoundError`); `.codegg/` retention **reproduces** (only `context_artifacts` carries a 7-day, 100 MB prune); the doubled child answer **reproduces** and is repaired by WP-D item 3. | Met, with two residuals carried to A005 |

## 3. Production implementation evidence

Seven commits carry the production change. The rest of this record is
about what was *not* changed: the report's own mechanisms were not trusted,
and two claims that the tree already answered were adjudicated rather than
re-fixed.

## 4. Verification executed

```
cargo test -p codegg --lib --locked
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
  payload. WP-A is the proof: the `context_read` headline and the
  "do not re-fetch" tail are now mutually exclusive.
- A fact is carried once per result. WP-D item 3 is the proof: the
  recorded payload is the answer, and the tail names that it was excluded
  rather than repeating it.
- `ok:false` means the call did not complete. WP-B is the proof.
- A vacuous test run is never a pass. Verified on both channels since
  `4baa9479f` and `72b0c414d`.
- An aborted response is visible to its parent as data. WP-D item 2 is
  the proof.
- No guard was weakened and no test was deleted or `#[ignore]`d.
- Every lane used an isolated `HOME`, `XDG_*` and `CODEGG_DAEMON_HOME`
  under `/private/tmp`.

## 6. Residual claims carried to A005

**S11.2** — `src/tool/read.rs::ReadTool::execute` answers a non-UTF-8
input with `stream did not contain valid UTF-8` and names no remedy, while
the tool's description promises one. Reproduced on the current binary.

**S11.8** — a run writes `.codegg/` and nothing prunes it; only
`context_artifacts` carries a retention rule. Reproduced and recorded;
no agent-authored file was deleted to satisfy it.

Both are work packages WP-E and the S11.8 record in A005. This record
does not claim them.

## 7. Source verification

2026-12-07 — the seventeen verdicts, the seven commits, the live probe's
four recorded lines and the two residuals were checked on this tree. The
adjudication's authority is `plans/implementation/agent-findings-corrective/002-second-report-reproduced-defects.md`
§1, and the report itself is `agentfindings.md` (git-ignored, never
committed).
