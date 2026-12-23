# The corpus states the status the evidence supports (A010)

Status: **closed**. Implemented 2026-12-08: the three record headers, the registry rows, the harness record and the acceptance document's block are in place; closing quick gate green on `39cbe3708`. See `plans/closure/agent-findings-corrective/009-status.md`.
Repository baseline: `ab490ee0d` on `feat/auto-20261128-eff72923`.

Source record: the 2026-12-08 read-only audit of the owner's acceptance
document `/Users/davidbowman/projects/screenshots/current_issues.md`.
The corrective work is materially complete, but several closure records and
registry rows still describe work as open that later closed. This pass is
documentation only.

Prior passes: A006
(`plans/implementation/agent-findings-corrective/005-workspace-codegg-retention.md`)
and A007
(`plans/implementation/agent-findings-corrective/006-toast-opaque-background.md`),
whose closures are two of the facts this pass propagates.

## 0. What this pass covers

| Record or row | Current word | Evidence that supersedes it |
|---|---|---|
| `plans/closure/closure-evidence-completion-corrective/003-status.md` header | conditionally closed | its own §8 (2026-12-07) and registry row E003 say closed |
| `plans/closure/session-panel-information-and-snippet/001-status.md` header and the P001 registry row | criterion 1 not demonstrated | E008's receipt `p001-session-frame-20261207T055411Z-397.json` records `criterion_1_met: true`, empty `failures` and empty `missing_rows` |
| `plans/closure/session-panel-information-and-snippet/004-status.md` header and the three P004 registry rows | the toast's missing background is recorded, not fixed | A007's closure and its 8-to-0 live measurement |
| the Session panel package rows | active with the stale P004/toast condition | P001, P002, P004 and P005 closed; P003 still conditionally closed on its own selected-block assumption |
| the `A001 remaining acceptance items` row under `Acceptance and usability corrective` | active — "connection addressing, the panel proof frames and the remaining live runs are open" | the re-key proof, the panel frames and the `/connect` frames now exist; the residual must be audited rather than repeated |
| `plans/implementation/agent-harness-capability-corrective/001-verified-tool-outcomes-and-output-bounds.md` and its registry row | ready for handoff / ready | F1, F6, F8 and F9 landed in `58094ca58`, `5bdf0afd5`, `0510bb482` and `c564ca448`; F7 is `cd0c853a1`, which the acceptance document already reads correctly; no closure record exists |
| `plans/subsystems/closure-evidence-completion-corrective-addendum.md` header and §12 | already updated by the registration pass | the header names twelve milestones and the eleven E001-E011 rows match their records; E012 is ready and has no record yet |

## 1. Adjudication

Every row above has the same defect: the evidence moved and the status word
did not. None of them is a production finding, and none reopens a closed
scope. The repair is a dated block beside the old text, not a rewrite of the
history. The closures that remain genuinely conditional are P003 (the selected-block
assumption), E005 (the model-description condition, owned by E012), and the
agent-media P005 and P006, which share E005's one condition; none is closed by
this pass.

The harness plan is the one case where the corpus is missing a closure
record, not just a status word. Its work packages are committed, so the pass
must verify each one against the tree before writing the record. A committed
hash is not evidence by itself.

## 2. Objective

Every closure record, registry row and roadmap status word states the status
its evidence supports, and every executed plan has a closure record. A reader
who follows the registry reaches the record that proves the word.

## 3. Invariants that must not regress

- Closure records are historical evidence: a status line is replaced, and the
  dated block quotes the prior line and states the new word; no other
  paragraph is rewritten in place.
- A status word is one of the registry's vocabulary words.
- A `closed` word has a closure record that says `closed` and
  names the evidence.
- P003, E005 and any other still-conditional milestone stays conditional.
- No production code, test, guard or manifest changes.
- No comment-budget or skill-corpus ceiling changes.

## 4. Scope

### In scope

- The seven rows above, plus the closure record and plan header of the harness
  corrective.
- The acceptance document's superseding block for `/connect`, the editor
  residual and the two persistence observations.
- The closure-evidence addendum's status line and §12 rows (verification
  only; WP-D expects no change).
- A link and vocabulary check over every touched row.

### Explicitly out of scope

- Closing P003, E005, A003 or A004.
- Reopening the A005 or A007 production scope.
- Rewriting any dated historical block.
- Any code, test or guard change.

## 5. Work packages

### WP-A — the three closure-record headers

In each record, add a dated block that quotes the current header and states
the word the evidence supports. Change the header itself to that word.

- E003: cite §8 and E008's receipt; the record already says the condition is
  discharged.
- P001: cite E008's receipt `result` — `criterion_1_met: true`, `checkpoint_seq`
  7, `snapshot_bytes` 11790, and empty `failures` and `missing_rows` — and its
  two frames. The receipt has no `snapshot_revision` key, so the block must not
  claim one. The criterion 1 live half is met, so the header becomes closed.
- P004: cite A007's closure and the 8-to-0 measurement; the one cosmetic
  condition is gone, so the header becomes closed. E009's five gates remain
  the record's other evidence.

Acceptance evidence: each header and its dated block agree; each block quotes
the old text; no other paragraph is edited.

### WP-B — the registry rows

Update every row that repeats a superseded word:

- P001: closed, citing E008's receipt.
- P004: closed, citing A007; remove the toast sentence from the status cell.
- Session panel package, both the `Active now` summary and the
  `Active subsystem roadmaps` row: P001, P002, P004 and P005 closed;
  P003 conditionally closed on the selected-block assumption. Do not close the
  package while P003 is conditional.
- `Acceptance and usability corrective | A001 remaining acceptance items`:
  audit the plan and its closure record against the re-key proof, the panel
  frames and the two `/connect` frames. Close it if every gate is
  evidenced; otherwise restate the actual residual and remove the items the
  frames discharge.
- The harness corrective: from ready to closed, linked to the new closure
  record.

Acceptance evidence: each row's word matches its record; no row repeats a
condition its record has discharged.

### WP-C — the harness plan's closure record

Verify each change the plan names against the tree before writing the record:

- F1 approval-timeout source classification: `58094ca58`.
- F6 grep paging: `5bdf0afd5`; F8 glob paging: `0510bb482`;
  F9 repo-map filter disclosure: `c564ca448`.
- F7 matched-range label: `cd0c853a1`, which the acceptance document already
  reads correctly.
- F2-F5 and F10-F14: no change, with the plan's stated disposition.

Create `plans/closure/agent-harness-capability-corrective/` (it does not exist
yet) and write `001-status.md` there with the closure template's twelve
sections and a requirement-to-evidence matrix. If any named change is absent
from the tree, record it as an unresolved finding and do **not** close the
plan.

Acceptance evidence: the closure record; the plan header moved from
`ready for handoff` to `implemented`; the registry row linked
to the record.

### WP-D — the closure-evidence addendum

The registration pass already updated the status line and every §12 row,
including E012's `ready` word. Verify each row against its record or plan and
change nothing unless a row disagrees; add a dated verification block only if
one does. The E005 row keeps its condition until E012 discharges or restates
it.

Acceptance evidence: every §12 row's word matches its record or plan; no row
is rewritten.

### WP-E — the acceptance document

Add one dated block that supersedes the stale lines without rewriting them:

- The `/connect` INS/NOR live proof exists:
  `proof-connect-ins-filter-150x45.png` shows the INS badge, the query
  `opencode_` and the filtered rows;
  `proof-connect-nor-after-esc-150x45.png` shows NOR after `Esc`
  with the query retained and the footer `Esc close · i filter · j/k/↑/↓ select
  · Enter choose`. Line 150's "live proof pending" is superseded.
- The editor tab is the one remaining provential half; cite A008.
- F7's commit is `cd0c853a1`; the document already reads it correctly, so
  verify it and change nothing.
- The two recorded-not-repaired persistence observations are owned by A009.

Acceptance evidence: the dated block; the old lines unchanged above it.

## 6. Failure, restart and contention semantics

Not applicable: this pass changes no runtime behaviour. Its failure mode is a
status word that contradicts its record; the mitigation is the per-row check
in WP-B and the link check in §8.

## 7. Compatibility and migration

No schema, protocol or storage change. Old readers see the same documents with
new dated blocks. Registry rows keep their table shape.

## 8. Required tests

No production tests. The required checks are:

- every touched record's header and dated block agree;
- every touched registry row's word appears in the linked record;
- every new link resolves;
- `git diff --check` is clean on the tracked diff, and every new file is
  checked separately because `git diff` does not inspect untracked files;
- `git status --short` lists only `plans/` paths — no code or test file, and
  no path outside the worktree.

## 9. Required verification

```bash
git diff --check
git diff --name-only
git status --short
python3 scripts/check_doc_budget.py
scripts/verify.sh quick
```

`git diff --name-only` must list only `plans/` paths. The acceptance document
is outside the worktree and never appears in `git diff`; it is read and edited
in place, not staged.

`scripts/verify.sh full` is not required because no code or test
changes; if one becomes necessary, the plan is amended first.

## 10. Documentation updates

The records and rows named in §0, the harness closure record, the
closure-evidence addendum, and the acceptance document's dated block.

## 11. Acceptance criteria

- E003, P001 and P004 say closed and cite the evidence that discharged them.
- Every registry row that repeated a superseded word is corrected.
- The Session panel package row names only P003's real condition.
- The A001 acceptance-usability row is either closed with evidence or restated
  with its actual residual.
- The harness plan has a closure record and its row says closed.
- The closure-evidence addendum matches its eleven records and lists E012.
- The acceptance document's block supersedes the stale `/connect` line and
  records the editor residual and the two persistence observations; the F7
  hash is verified, not "corrected".
- The diff contains no code or test change.
- `scripts/verify.sh quick` is green.

## 12. Stop conditions

The agent must stop and report rather than improvise when:

- the evidence contradicts the proposed word;
- a milestone's condition is still open (P003, E005, and P005/P006 under
  E005) and the row would close it anyway;
- the harness plan names a change that is absent from the tree;
- the acceptance document is unavailable or read-only;
- a correction would require rewriting a historical paragraph instead of
  adding a dated block.

## 13. Closure evidence required

- Dated blocks in the three records; the addendum only if a row disagreed.
- The corrected registry rows.
- The harness closure record with its matrix.
- The acceptance document's block.
- `scripts/verify.sh quick` and `git diff --check` results.

## 14. Handoff notes

- The audit's line references are evidence of where to look, not the contract:
  read the row key and the record, then edit.
- Do not "helpfully" close P003 or E005. Their conditions are real.
- The F7 hash already reads `cd0c853a1` in the acceptance document and the
  change is in the tree; do not invent a transcription error to fix.
- The harness plan's F2-F5 and F10-F14 were dispositioned as no change by the
  plan itself; do not count them as unfinished code.
