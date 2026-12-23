# Closure Evidence Completion E001 — Status and Evidence Reconciliation

Status: implemented — closed; closure record `plans/closure/closure-evidence-completion-corrective/001-status.md`.
Repository baseline: `612a575c1` (branch `feat/auto-20261128-eff72923`, clean tree; the five lines landed at `7f116a08a`)

Source roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`
Long-term requirements: `plans/000-long-term-specification.md#25-tui-target-behavior`, `plans/002-long-term-roadmap.md`
Applicable ADRs: none. This milestone changes status words and description, not a contract.
Primary class: polish (corpus truthfulness)

## 1. Objective

Make the five lines' roadmap headers, §12 tables, implementation-plan headers, closure records and registry rows state the same status word, and make that word match the evidence each closure record names. Correct the three documentation drifts the review found where they describe a rule the code no longer follows.

One bounded outcome: no reader of the planning corpus can conclude that a closed milestone is still proposed, or that a conditional milestone is closed, without meeting a dated correction block that explains the change.

## 2. Why this milestone is ready

- Every closure record and every source path this plan touches exists at `612a575c1`; the review read them.
- No ADR, no migration and no production behaviour is involved.
- The five lines' closure records already carry the dated correction blocks for most of their status moves; this milestone fills the remaining gaps and aligns the tables that were never re-stamped.
- The registry's status vocabulary is defined in `plans/registry.md` and `plans/README.md`; this milestone uses those words rather than inventing one.

## 3. Current implementation evidence

The review recorded the exact state in the addendum's §4. The load-bearing facts:

- All five subsystem addenda still begin `Status: proposed`. The §12 tables still read `ready` or `proposed` for milestones whose closure records are `closed`, `conditionally closed` or `blocked`.
- The implementation plans under the five directories still carry their pre-landing status lines (`ready for handoff`, `proposed`, `needs R001`).
- `plans/closure/provider-reasoning-metadata-truthfulness-corrective/001-status.md` states that `ProviderConnectionFactory::with_test_capture_base` has no caller outside `codegg-providers`. It does: `tests/agent_loop/opencode_go_connection_trajectory.inc` calls it. It also states the live selector receipt cannot be produced in this environment; the addendum's E002 explains the narrower real gap.
- `plans/closure/sessionless-workspace-authority-corrective/006-status.md` §§10–11 still say the repository gate “was not run” and the capability “stays conditionally closed” under a `closed` header and a 2026-12-05 correction.
- `plans/closure/session-panel-information-and-snippet/002-status.md` and `005-status.md` carry `closed` headers while their §§1/9/11 say `conditionally closed`.
- `plans/closure/agent-media-and-browser/003-status.md` §1 retains a correction that says “P003 is blocked, not closed” after the dependency was discharged; the status line and §10–§12 are the current truth.
- `plans/closure/tui-absence-and-box-behaviour-corrective/B005.md` breaks the `NNN-status.md` naming convention; the registry cites that path.
- `plans/registry.md` uses `active — … all closed` for a fully closed line, and its B003 row keeps a caveat that reads as an open gate after the four `/models` receipts satisfied it.
- `crates/codegg-protocol/src/core.rs` documents `KNOWN_REASONING_EFFORT_LABELS` as “the order the frontend's `/reasoning` cycle falls back to when no per-model capability record is available”. The landed rule is that no effort label is offered without a record.
- `crates/codegg-tui/src/components/dialogs/model.rs::ModelDialog::has_ladder` is documented as “the reasoning options one model offers”; it is `!options.is_empty()` and always true because `Inherit` is always present.
- `docs/browser.md` says the egress policy “checks only the initial URL”; the implementation checks top-level navigation and URLs the tool opens, and ADR-0083 decision 13 excludes subresource, DNS and redirect interception.

## 4. Invariants that must not regress

- A closure record is historical evidence. Correct it with a dated block that quotes the old and new text; never rewrite the old paragraph in place.
- A closed milestone's production contract is not reopened by a status edit.
- `plans/registry.md` is the control surface, not a second narrative. Its rows stay summaries that point at the record.
- A table row may only shrink toward the truth. Do not add a caveat that makes a closed milestone read as conditional unless the record itself is conditional.
- The comment-budget and legibility ratchets are unchanged; this milestone trims or re-banks only through their owning scripts.

## 5. Scope

In scope:

- the five subsystem addenda under `plans/subsystems/` named in the roadmap;
- the twenty-five milestone plans and closure records under the five subsystem directories;
- the registry rows that summarise those five lines;
- the one filename correction for B005;
- the three documentation drifts named in §3.

Out of scope:

- any production code change;
- any new guard script (the recurrence rule is recorded in the roadmap, not enforced by a new corpus-wide parser in this milestone);
- closure records outside these five lines;
- the addendum's E002–E007 evidence work.

## 6. Required changes

### Core / planning corpus

- Update each of the five addenda's `Status:` line to the word its milestones imply: `closed` for TUI absence and sessionless; `active` for provider reasoning, session panel and agent media, with the conditional/blocked words named in the same line.
- Rewrite each §12 table row to the closure record's status word, add the closure record path, and replace the blocker cell with the current condition or “none”.
- Update each implementation plan's `Status:` line to `implemented` or the closure word the record uses. A plan is not a closure record; use `implemented` where the record is `closed` and the plan's own contract is satisfied.
- Add a dated correction block at the top of each closure record whose header and body disagree. The block quotes the old and new status paragraphs verbatim. The records that need one at minimum: B002, B004, B005, C006, P002, P005, MED-P003. Add one to any other record the sweep finds.
- Rename `plans/closure/tui-absence-and-box-behaviour-corrective/B005.md` to `005-status.md` with `git mv`, and update every inbound reference (the registry and any roadmap/plan link).
- In `plans/registry.md`: change the five-line summary and detail rows to the same words as the records; narrow the B003 caveat to a statement that the four `/models` receipts satisfy criterion 2; correct the R001 blocker to the discovery-seam gap; split the P005/P006 blocker into local-only and credential-bound; qualify the provider D1 sentence as effort-only.

### Documentation corrections

- `crates/codegg-protocol/src/core.rs`: the `KNOWN_REASONING_EFFORT_LABELS` doc must say the set is a recognised-vocabulary convenience set, not a fallback offer. Keep the “preserved verbatim” sentence.
- `crates/codegg-tui/src/components/dialogs/model.rs`: the `has_ladder` doc must say what the predicate means today, or the predicate is renamed in E002. Until E002 lands, the doc says it reports “at least one option, which is always true because `Inherit` is present” — a truthful description of a predicate E002 will tighten.
- `docs/browser.md`: replace “checks only the initial URL” with “checks the top-level navigation and every URL the tool opens; DNS answers, redirects and subresource requests are not filtered”. This matches `EgressPolicy::check` and ADR-0083 decision 13.
- `architecture/provider.md`: the capture-seam paragraph must name the root-package test that calls `with_test_capture_base` and must not say the seam is unreachable from outside `codegg-providers`.

## 7. Ordered work packages

### A — Inventory the contradictions

Intent: produce one table of every status surface the five lines own, with the current word and the word its closure record carries.

Required changes: a working checklist (not a committed file) covering 5 addenda, 25 plans, 25 closure records and the registry rows. Record the exact old text.

Acceptance: the checklist names every mismatch before any edit; no mismatch is discovered after the edits are declared complete.

### B — Roadmap headers and §12 tables

Required changes: the five addenda.

Acceptance: each header is one of the registry's status words; each §12 row's status equals the first status word of its closure record; each row links the record; the blocker column names the remaining condition or says none.

### C — Implementation plan headers

Required changes: the 25 plan files.

Acceptance: no plan says `ready for handoff`, `proposed` or `blocked` when its milestone's record is `closed` or `conditionally closed`. A blocked milestone's plan keeps `blocked` and names the blocker.

### D — Closure correction blocks and the B005 rename

Required changes: dated correction blocks; the `git mv`; inbound reference updates.

Acceptance: every record's first `Status:` line, its dated corrections and its body agree; no `conditionally closed` or “quick was not run” paragraph survives without a correction block above it; `plans/closure/tui-absence-and-box-behaviour-corrective/B005.md` no longer exists and every reference resolves to `005-status.md`.

### E — Registry reconciliation

Required changes: the rows and the five-line summary; the provider and media blocker splits.

Acceptance: the registry's five rows, the five addenda's headers and the 25 records use the same words; the B003 row no longer reads as an open gate; the R001 row names the discovery seam; the P005/P006 rows separate the local rows from the credential-bound receipt.

### F — Documentation drift

Required changes: the three documentation edits in §6.

Acceptance: a reader of `core.rs` cannot conclude that the known-label set is still offered; a reader of `model.rs` cannot conclude that `has_ladder` means “has an effort choice”; a reader of `docs/browser.md` cannot conclude that tool-opened URLs are unchecked.

## 8. Failure, cancellation, restart, contention semantics

Not applicable: no runtime path changes. The only contention risk is a concurrent editor on the same planning documents; the milestone owns the five directories and the registry rows and must not touch unrelated rows.

## 9. Compatibility and migration

No wire, storage or config change. Historical closure records stay readable; the dated correction blocks are additive. The B005 rename changes a path, so every link is updated in the same commit and the old name is recorded in the correction block.

## 10. Required tests

No new Rust tests. The following checks must pass:

- `python3 scripts/check_adr_integrity.py`
- `python3 scripts/check_doc_budget.py`
- `python3 scripts/check_comment_budget.py`
- `python3 audit_legibility.py`
- a scripted grep sweep proving no renamed path is still cited.

## 11. Required verification commands

```bash
python3 scripts/check_adr_integrity.py
python3 scripts/check_doc_budget.py
python3 scripts/check_comment_budget.py
python3 audit_legibility.py
git grep -n "B005.md" -- plans || true
git grep -n "Status: proposed" -- plans/subsystems/tui-absence-and-box-behaviour-corrective-addendum.md plans/subsystems/sessionless-workspace-authority-corrective-addendum.md
```

The last two are inspection commands, not pass/fail gates: they must return no stale reference in the five lines and no `proposed` header on a line whose milestones are all closed.

## 12. Documentation updates

This milestone is documentation. The user-facing `docs/tui.md` and `docs/browser.md` changes are limited to the egress sentence in §6. No architecture contract is amended beyond the three drifts.

## 13. Acceptance criteria

1. All five addenda carry a status word consistent with their milestones, and their §12 rows link the closure records and carry the same word.
2. All 25 implementation plans carry a status word consistent with their records.
3. Every closure record whose header and body disagreed has a dated correction block quoting the old and new text; no uncorrected contradiction remains.
4. `B005.md` is renamed to `005-status.md`; every inbound reference resolves.
5. The registry's five rows, the five addenda and the 25 records agree; the B003, R001, P005 and P006 rows are corrected as §6 requires.
6. The three documentation drifts are corrected.
7. The four guards in §10 exit 0.

## 14. Stop conditions

Stop and report rather than improvise if:

- a closure record's status cannot be determined from its own text and its plan;
- an edit would require changing a historical paragraph in place rather than adding a correction block;
- a registry row outside the five lines would need to change to keep a table consistent;
- the B005 rename would break a link outside `plans/`;
- a guard's ceiling would need to be raised. Trim instead.

## 15. Closure evidence required

- The checklist from work package A, with the final state.
- The four guard outputs with exit codes.
- A `git diff --stat` naming only the five line directories, the three documentation files and the registry.
- A grep result proving the old B005 path is gone and every reference resolves.
- A closure record stating the old and new status word for each of the five lines.

## 16. Handoff notes

This is the first milestone of the line and the only one that touches the corpus. Land it before E003 and E006 cite the corrected words. Do not use it to reopen a production decision: if a status is `conditionally closed`, the disposition is to keep the word and name the condition, not to close it by editing.
