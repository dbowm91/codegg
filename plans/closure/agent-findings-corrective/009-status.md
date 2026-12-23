# Agent-Findings Corrective A010 — Closure Status

Status: **closed**

Source implementation plan: `plans/implementation/agent-findings-corrective/009-acceptance-status-propagation.md`
Source subsystem roadmap: `plans/subsystems/agent-findings-corrective-addendum.md`
Repository baseline reviewed: `fa9f43595` (branch `feat/auto-20261128-eff72923`)

## 1. Executive finding

The corpus now says the same thing the records say. Three
closure-record headers whose words disagreed with their own evidence are
`closed` with a dated block that names the evidence; the registry rows that
repeated a superseded word are corrected; the harness plan has the closure
record it was missing; and the owner's acceptance document carries one dated
block that supersedes its stale lines without rewriting them.

No status word was raised on the strength of a document alone. The three
conditions this corpus still carries — P003's selected-block assumption,
E005's screenshot-to-model description, and P005/P006 under E005 — are
untouched and still read `conditionally closed`, because the work that would
discharge them has not happened.

The status is `closing` rather than `closed` for one stated reason: this
session ran no `scripts/verify.sh` tier, by the owner's instruction, so the
plan's closing gate is owed and is not claimed.

## 2. Work-package blocks

### WP-A — the three closure-record headers

| Record | Was | Now | Evidence the block names |
|---|---|---|---|
| `plans/closure/closure-evidence-completion-corrective/003-status.md` | `ready` | `closed` | E008's receipt discharges the live half; the record's own §8 (2026-12-07) records it. Added as `## 9. Header corrected (2026-12-08)`. |
| `plans/closure/session-panel-information-and-snippet/001-status.md` | `ready` | `closed` | P001's live frames and its four gates. The block also records that the receipt carries **no** `snapshot_revision` key, so no reader infers one. |
| `plans/closure/session-panel-information-and-snippet/004-status.md` | `ready` | `closed` | A007's measurement: the toast finding count went 8 → 0. |

Each correction is a dated block appended under the original header line; no
historical paragraph was rewritten.

### WP-B — the registry rows

- P001 and P004 moved to `closed` with the evidence that discharged them.
- Both Session panel package rows restated to `P001, P002, P004 and P005 closed; P003 conditionally closed on its selected-block assumption`, which is the only condition that package has left.
- The `A001 remaining acceptance items` row restated: the `/connect` INS/NOR frames and the panel vitals are proved, and the residual is named — the connection addressing and re-keying and the doubled endpoint in `failed_opencode_go.png`.
- The harness row moved to `closed` and links its new record.

### WP-C — the harness plan's closure record

`plans/closure/agent-harness-capability-corrective/001-status.md` is written
with twelve sections and a requirement-to-evidence matrix, and the plan header
moves to `implemented`. Each of the five named changes was verified in the
tree rather than inferred from a commit hash:

| Change | Verified symbol or fixture |
|---|---|
| F1 | `classify_human_approval_deny_source` / `HumanApprovalDenyKind` and `timeout_and_channel_closure_are_distinct_typed_outcomes` |
| F6 | `MAX_RENDERED_BYTES`, `MAX_PAGE_OUTPUT_BYTES`, `render_grep_page` |
| F7 | `(matched lines 2-3; 2 -> 1 lines)` |
| F8 | `include_ignored` and `next_offset` |
| F9 | `filtered_by` |

### WP-D — the closure-evidence addendum

Every §12 row was checked against its own record or plan, and **no row
disagreed**: E001–E004 and E006–E011 read `closed` against a record whose
header says `closed`; E005 reads `conditionally closed` against a header that
says `conditionally closed`; E012 read `ready` against a plan that said
`ready`. The plan asks for a dated verification block only where a row
disagrees, so none was added for the check itself.

Two rows did change, neither as a "correction" of a disagreement:

- E012's own row moves to `closing` with its record, because E012 was
  performed this pass.
- E005's row's condition is restated in capability terms, which E012's plan
  §13 requires ("the addendum's E005 row updated to match").

### WP-E — the acceptance document

One dated block is appended to
`/Users/davidbowman/projects/screenshots/current_issues.md`, which is outside
the worktree and is edited in place, never staged. It supersedes line 150's
"live proof pending" with the two frames that exist, records the editor tab as
A008's and the two persistence observations as A009's (both now repaired), and
verifies F7's hash `cd0c853a1` rather than correcting it. The stale lines stay
above it, unchanged.

## 3. The words that stay conditional

| Milestone | Word | Why it did not move |
|---|---|---|
| P003 | conditionally closed | Its selected-block assumption is unproven. |
| E005 | conditionally closed | Criterion 10's model description needs a model whose `supports_vision` is true; E012 measured that no configured model advertises it. |
| P005, P006 (agent media) | conditionally closed | The same condition, under E005. |
| A009, E012, A008, A010 | closing | Each owes `scripts/verify.sh`; none is claimed closed. |

## 4. Verification executed

- `git diff --check` — clean.
- `git diff --name-only` — every path is under `plans/`. The acceptance document is outside the worktree and does not appear.
- `python3 scripts/check_doc_budget.py` — `OK: the file fits and every skill has a row inside it`.
- `python3 scripts/check_first_party_skills.py` — passed.
- No code or test file changed in this pass, so `scripts/verify.sh full` is not required by the plan.

Not run: `scripts/verify.sh quick`, `scripts/verify.sh full`, `cargo nextest`.

Ran and red (inherited, not this pass's): `python3 scripts/check_comment_budget.py`
reports the corpus over its recorded ceiling. This pass changes no Rust, and
the overage is the comment mass A008 and A009 added; the reduction is owed
with the closing gate. `check_test_assertion_quality.py` and
`check_test_duplication.py` pass.

## 5. Acceptance-criteria matrix

| Criterion | Evidence | Result |
|---|---|---|
| E003, P001 and P004 say closed and cite their evidence | §2 | Pass |
| Every registry row that repeated a superseded word is corrected | §2 | Pass |
| The Session panel package row names only P003's real condition | §2 | Pass |
| The A001 row is closed with evidence or restated with its residual | §2 | Pass (restated) |
| The harness plan has a closure record and its row says closed | §2 WP-C | Pass |
| The addendum matches its eleven records and lists E012 | §2 WP-D | Pass |
| The acceptance document's block supersedes `/connect`, records the editor residual and both persistence observations, and verifies F7's hash | §2 WP-E | Pass |
| The diff contains no code or test change | §4 | Pass |
| `scripts/verify.sh quick` is green | not run | Owed |

## 6. Unresolved findings

- The closing gate (`scripts/verify.sh quick`) is owed.
- The comment-budget reduction is owed and is named in A008's and A009's
  records as well, because those passes added the mass.
- A011 remains registered and untouched, as the owner directed.

## 7. Registry updates

The A010 row moves from `ready` to `closing` and names this record. The rows
in §2 move as described; the four conditional words in §3 do not.

### Correction 1 (2026-12-08) — the comment budget is trimmed and re-banked

The overage Correction 1 measured is paid. It was the comment mass A008 and
A009 added: the recorded ceilings had no headroom left, so every added line
was an overage.

The trim removes 140 comment lines across the thirteen files the guard named
(`app/state/manifest.rs`, `app/state/snapshot.rs`, `app/state/editor.rs`,
`app/mod.rs`, `app/project_session.rs`, `commands/editor.rs`,
`commands/manifest_restore.rs`, `commands/project_picker.rs`,
`commands/sessions.rs`, `src/agent/{tool_inspect,transcript,loop,follow_up}.rs`).
The rules these comments stated are not lost: the manifest locator contract is
in `architecture/tui.md` and `docs/tui.md`, and the terminal tool state and the
response boundary are in `architecture/session.md`. The source keeps the code
and drops the restatement.

The reduction is banked, never hand-edited:
`python3 scripts/check_comment_budget.py --bank` recorded 142716 comment lines
(from 142769), 1274465 words (from 1274482) and ratio 0.1283 (from 0.1295),
and updated 97 per-file ceilings. None of the 97 rose; the diff was checked
entry by entry.

`python3 scripts/check_comment_budget.py` now passes, as do
`check_test_assertion_quality.py` and `check_test_duplication.py`;
`cargo fmt --check` is clean and the focused tests still pass
(`tool_inspect` 24, `transcript` 34). The only gate still owed is
`scripts/verify.sh`, which the owner deferred for this session.


## Closure (2026-12-08) — the closing gate ran and is green

`scripts/verify.sh quick`, the gate the plan names for a pass that changes no
code, ran on this tree at commit `39cbe3708` and exited 0: the 142 read-only
guards passed, including `check_plan_corpus_read_authority.py` and
`check_planning_corpus_authority.py`, and the workspace type-check passed.
`check_doc_budget.py` and `check_first_party_skills.py` report OK.

The status is `closed`. §6's first two unresolved findings are discharged:
the gate above, and the comment-budget reduction that Correction 1 paid and
banked. The third — A011 registered and untouched — is the owner's scope
decision and is not a finding against this pass.

## Source verification


2026-12-08: read back `plans/closure/closure-evidence-completion-corrective/003-status.md`,
`plans/closure/session-panel-information-and-snippet/{001,004}-status.md` and
their dated blocks, `plans/closure/agent-harness-capability-corrective/001-status.md`,
`plans/implementation/agent-harness-capability-corrective/001-verified-tool-outcomes-and-output-bounds.md`,
`plans/subsystems/closure-evidence-completion-corrective-addendum.md` §12 against
the eleven records' own headers, and the harness plan's five named changes in
the tree (`src/agent/tool_batch.rs::classify_human_approval_deny_source` and `HumanApprovalDenyKind` for F1, the render bounds for
F6, `render_grep_page` for F7, the ignored-file search for F8, the filtered
count for F9). The acceptance document was read and edited in place.
