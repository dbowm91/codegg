# Agent-findings corrective pass (A003)

Status: **active**. Registered 2026-12-06.
Repository baseline: `77a824562` on `feat/auto-20261128-eff72923`.

Source record: `agentfindings.md` in this worktree (git-ignored, never committed),
537 lines, written 2026-12-06T23:48 by the harness session itself on
`opencode_go/deepseek-v4.1-flash` at `max` reasoning, given the owner's verbatim
acceptance prompt. It declares that it supersedes the 2026-12-06T13:53Z report
that A002 was written from.

Prior pass: `plans/implementation/agent-findings-corrective/001-p0-p3-corrections.md` (A002).

Applicable contracts: `architecture/tool.md` (result envelope),
`architecture/tool_program.md` (frozen manifest), `architecture/agent.md`
(delegation, progress recovery), `architecture/writer_permit.md` (checkout writers),
`architecture/security.md` (sandbox profile and deny paths).

## 0. Why this pass exists, and the one thing it corrects about A002

The owner's acceptance document requires the report to be reviewed for actionable
items, a corrective plan written and registered, and that plan executed. This is
the plan for the second report.

It begins by rejecting a premise. The report was produced by a session whose
binary predated several A002 landings, so it reports as live defects things this
tree already fixed. Every claim was therefore re-adjudicated against `77a824562`
before any code was planned, by reading source and history rather than the
report's prose. Three of seventeen claims are **already fixed**, four are
**partial**, six **reproduce**, and four could not be determined from source at
all. The adjudication is the authority for this pass; the report is evidence
about an older binary, and it is cited that way.

The lesson for the next live run is a stop condition on the run itself: a
harness report produced by a binary that is not the tree under test answers a
question nobody asked. A003 therefore adds WP-F, which re-probes the
undetermined claims on the current binary and records the commit it ran.

## 1. Adjudication of the second report (baseline `77a824562`)

| # | Report claim | Verdict | Evidence (path + symbol) |
|---|---|---|---|
| 1 | Sandbox advertises credential-deny but `~/.ssh/id_rsa` opens (S3) | FIXED, wording still absolute | `crates/codegg-sandbox/src/policy.rs::sensitive_deny_paths` lists `~/.ssh`, `~/.aws`, `.config/gh/hosts.yml`, `.codegg`; `crates/codegg-sandbox/src/seatbelt.rs::sbpl_profile` emits the denies after the re-allows. `src/tool/bash.rs::description` states the policy unconditionally, while `crates/codegg-sandbox/src/lib.rs::sandbox_profile_for_mode` maps `DangerFullAccess` to `FullHost`, which installs no config. |
| 2 | A zero-test run is headlined passed with `no_tests:false` (S4) | FIXED | `src/test_runner/runner.rs::build_summary` returns `no_tests: 0 tests selected (not a pass)`; `src/test_runner/types.rs::TestStatus::NoTests`; `src/test_runner/report.rs::format_test_report_with_cap`; `src/tool/test.rs::test_completion_status`. Landed `4baa9479f` and `72b0c414d`. Residual by design: `src/test_runner/parse.rs::is_no_tests` requires a recognized runner, so unrecognized output stays a pass rather than a guess. |
| 3 | The marker's `summary` re-embeds the whole prose report (S4.2) | REPRODUCES | `src/tool/test.rs::run_scheduled_test` sets the marker field `summary` to the full prose report and then emits that report plus the marker. |
| 4 | A child cannot call any git tool; `denied: approval timeout` (S5) | PARTIAL | `src/permission/approval.rs::with_approval_timeout` is the only producer of `approval timeout`: a bounded wait that denied because no decision arrived. It is not a policy refusal and not `crates/codegg-core/src/approval.rs::ApprovalSnapshot::narrow_for_child`, which errors as a ceiling. The git tools' approval class was not located, so the fix must start by finding it. |
| 5 | Sibling children share one checkout; an aborted response reads as success (S6) | PARTIAL | The sentence is produced at `src/agent/follow_up.rs::peer_observation_notice`; `src/tool/task.rs` placement defaults to `auto` unless directed. No structured abort field exists on a run or result record. |
| 6 | A one-line child answer is recorded twice (S7) | UNDETERMINED | `src/tool/task.rs` builds one `recorded_result` from one body; the append site for the terminal assistant message was not located. The report's own transcript evidence (two `model_message` rows) is the only support, and it came from the earlier binary. |
| 7 | Every child tool result carries a `context_read` remedy, truncated or not, beside a contradiction (S8) | REPRODUCES | `src/context/projection.rs::project_tool_output`: `recoverable = !handle.is_empty()` gates the header, and an under-budget success appends `[Full output inline; do not re-fetch via context_read.]` to the same payload that just said to use `context_read`. |
| 8 | The workspace root is undisclosed and rendered as `<workspace>` (S9) | PARTIAL | `src/agent/loop_output.rs::redact_local_paths` renders both placeholders and documents them as display-only. No single sentence in the session context says so. |
| 9 | `advisory-block` and `disposition: blocking` both execute (S10) | FIXED | `src/preflight/service.rs::advisory_sanitizer` rewrites the blocking vocabulary to advisory before it is emitted. |
| 10 | `validate_json` reports a correct invalid-document judgement as a tool failure (S11.1) | REPRODUCES | `src/tool/deterministic.rs::apply_validate_json_invalid_fix` rewrites `ok:true` to `ok:false` and `success` to false on `JSON_INVALID`, while the same file's description says `ok` is transport. `validate_toml` has no such rewrite. |
| 11 | `read` on a binary file names no remedy (S11.2) | UNDETERMINED | The single-line remedy is real in `src/tool/read.rs`; the UTF-8 failure site was not found under `src/tool/`. |
| 12 | `task board` refuses `mine_only` without `group_id` (S11.3) | REPRODUCES | `src/tool/task.rs` requires `group_id` before the `mine_only` filter, and neither the schema nor the description states the requirement. |
| 13 | `list` truncates with no paging contract, unlike `glob` (S11.4) | REPRODUCES | `src/tool/list.rs` offers only a larger `max_files`; `src/tool/glob.rs::render_glob_page` carries `offset`/`limit`/`next_offset`. |
| 14 | `python_script` denies `import os` in one mode and allows it in another (S11.5) | UNDETERMINED | No `src/tool/python_script.rs` exists; the policy was not located. |
| 15 | `tool_program` appends unrelated help to every failure (S11.6) | PARTIAL | `src/tool/tool_program.rs` appends the `Only tools whose contract is DirectOrProgrammatic` paragraph on every `!success`, not only on a manifest refusal. The reported call-count wording was not found. |
| 16 | `.codegg/` grows without bound (S11.8) | UNDETERMINED | No retention for test runs or context artifacts was found; exhaustive absence is not proven. |
| 17 | The transcript tail is sent twice per poll (S12) | REPRODUCES | `src/tool/task.rs::format_durable_task_get` inlines the tail into `text` and also emits the `transcript_tail` field; the recorded payload is likewise inlined into `text` and emitted as `recorded_result`. |

## 2. Objective

Repair the six reproduced defects, finish the four partial ones, and settle the
four undetermined ones on the current binary, so that a delegated run's result
carries each fact exactly once and every judgement the harness reports is about
the request rather than about the envelope.

## 3. Invariants that must not regress

- A tool result never asserts two contradictory next actions on one payload.
- A fact is carried once per result: a structured field owns a value, and prose
  may name it, not repeat it.
- `ok:false` means the call did not complete. A completed judgement about a
  document is a result value, never a failure.
- A vacuous test run is never a pass, on either channel.
- A page that truncates says how to continue, in the same result.
- An aborted response is visible to its parent as data, not only as prose.
- No guard is weakened and no test is removed, narrowed or ignored to make a
  package land.

## 4. Work packages

Each package is independently landable. WP-A through WP-C are the reproduced
defects and come first; WP-D and WP-E are the partials; WP-F settles what source
reading could not.

### WP-A — An envelope that names one next action (S8, S12)

Changes:
- `src/context/projection.rs::project_tool_output`: emit the `context_read`
  headline only when the payload was actually truncated; drop the
  `[Full output inline; do not re-fetch via context_read.]` tail or keep it as
  the only line, never both.
- `src/tool/task.rs::format_durable_task_get`: carry the recorded payload only
  as `recorded_result` and the transcript only as `transcript_tail`; `text`
  states the byte bound, the line count and the pointer instead of repeating
  either value.

Acceptance evidence: a test asserting the tail appears exactly once in the whole
result string, and that an under-budget success carries no `context_read`
instruction. The existing assertions in
`src/tool/task.rs::durable_task_get_carries_result_liveness_and_tail` that require
the payload and the tail inside `text` are rewritten to the new contract, with
old and new quoted verbatim in the commit body.

### WP-B — A judgement is not a failure (S11.1); a summary is one line (S4.2)

Changes:
- `src/tool/deterministic.rs::apply_validate_json_invalid_fix`: keep `ok:true`
  and `success` true for a document judged invalid, carry `valid:false` and the
  existing machine code, and align `validate_toml` to the same shape so the
  family answers one rule.
- `src/tool/test.rs::run_scheduled_test`: the marker's `summary` becomes one
  line naming the outcome; the prose report stays in the tool text only.

Acceptance evidence: a test asserting `ok:true` and `valid:false` for a document
with a trailing comma, and the same rule asserted for the TOML sibling; a test
asserting the marker's `summary` is shorter than the prose and contains no
newline.

### WP-C — A truncation can be continued; a board can be read (S11.3, S11.4)

Changes:
- `src/tool/list.rs`: the `glob` paging contract - `offset` in, `next_offset`
  and a seen count out - over the same bounded scan, with the rendered footer
  naming the continuation.
- `src/tool/task.rs`: `mine_only` without `group_id` answers the actor's own
  claims instead of refusing; the schema and description say which is required.

Acceptance evidence: a test that a truncated listing returns a `next_offset`
that resumes at the next entry with no repeat and no gap, and a test that
`mine_only` alone lists the caller's claims.

### WP-D — A delegated surface that can do the work (S5, S6, S7)

Changes, in this order:
1. Locate the git tools' approval class and pre-approve the read-only verbs
   (`status`, `diff`, `log`, `show`, `blame`, `rev-parse`, `branch`,
   `for-each-ref`) for a child. If a decision is genuinely required, the refusal
   names the missing capability and the remedy, and fails fast rather than
   waiting for a timeout that reads as a policy denial.
2. Represent an aborted response as data on the run record, so a parent that
   reads `status == completed` cannot mistake an unexecuted response for work.
3. Only after 1 and 2: determine whether the terminal assistant message is
   recorded twice, and if it is, record it once. The report's evidence came from
   the earlier binary, so this package reproduces the duplication first.

Acceptance evidence: a test that a child session's read-only git call is
allowed under the parent's mode without a decision; a test that an aborted
response sets the structured field; a test that a one-line child answer reads
back once.

### WP-E — Disclosure that cannot masquerade as corruption (S9, S3)

Changes:
- `src/tool/bash.rs::description`: state the credential deny and the write
  confinement as properties of the sandboxed profile, name the mode that
  installs no profile, and state the egress policy in the same sentence, since
  a reader currently learns neither.
- Disclose the workspace root once per session, or make the placeholder a token
  both the file tools and the shell accept, and say once that redaction is
  display-only.

Acceptance evidence: the description read back from the tool catalog; a test
that the disclosed token or root resolves to the same path the file tools use.

### WP-F — Settle the four undetermined claims on this binary (S11.2, S11.5, S11.8, S7)

A bounded live probe on `77a824562` plus source reading, one recorded line per
claim: reproduce, refute, or state what could not be observed. No fix is planned
for an unobserved claim. The probe records the commit and the binary hash so the
next report cannot inherit an unanswerable question.

## 5. Required verification

```bash
cargo test -p codegg --lib --locked
cargo test -p codegg-providers --lib --locked
cargo test -p codegg-tui --lib --locked
python3 scripts/check_comment_budget.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
cargo fmt --check
scripts/verify.sh full
```

## 6. Acceptance criteria

- Every one of the seventeen claims has a verdict on this tree, and each
  reproduced one has a regression test that fails before its fix.
- The tail appears once in a delegated result; a truncated listing continues; a
  validate judgement is not a failure; a vacuous run is still not a pass.
- No comment-budget ceiling is raised, no guard weakened, no test removed.
- `scripts/verify.sh full` green on the closing commit.

## 7. Stop conditions

- A package needs a contract change in `architecture/` that this plan does not
  name.
- A fix would require weakening a guard or narrowing a test.
- A reproduced claim turns out to be a probe artifact: record the refutation
  and do not write the fix.
- The full gate is red at baseline for a reason outside this plan: report it and
  keep the package landed rather than reverting a correct change.

## 8. Closure evidence required

- A dated block per package in `plans/closure/agent-findings-corrective/002-status.md`
  naming the commit, the test that proves the fix, and the verdict that changed.
- The four undetermined claims recorded with the binary and commit that settled
  them.
- The registry row moved to `closing`, then `closed`, with the gate result.

## 9. Handoff notes

The report's mechanisms are worth reading and not worth trusting. It named the
right seam for S7 (the terminal message is recorded before any formatter), the
wrong mechanism for S10 (already sanitized), and an absolute claim for S3 that
the sandbox layer contradicts for the two profiles it installs. Treat its
measurements as observations of an older binary and re-derive every verdict.
