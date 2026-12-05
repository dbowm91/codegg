# Closure Evidence Completion E011 — Corpus Citations and the Final Gate

Status: ready for handoff

Repository baseline: `612a575c1` (branch `feat/auto-20261128-eff72923`). The worktree carries the uncommitted E001–E007 pass and is the tree this gate runs on.

Source roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`

Source records: `plans/closure/closure-evidence-completion-corrective/003-status.md`, `007-status.md`, `plans/closure/session-panel-information-and-snippet/004-status.md`

Source plans: `plans/implementation/closure-evidence-completion-corrective/007-run-survival-and-transcript-guards.md` (§8)

Applicable ADRs: none

Primary class: polish (corpus truthfulness), with one repository gate.

## 1. Objective

Make the three mis-cited symbols true, settle E007's criterion-1 wording with the owner rather than around them (the owner chose branch (i) on 2026-12-05; work package C records it), and discharge the repository gate from the final tree with its baseline attributions re-measured.

## 2. Why this milestone is ready

- Each citation defect is a path that does not define the symbol it is paired with, verified by reading both files. The correction is a quote, not a judgement.
- The E007 wording question is a recorded decision with two named branches; the record already states that the plan was not re-worded to make itself pass. As of 2026-12-05 the owner chose branch (i), so the plan's §8 carries a dated correction block rather than a silent edit; §3 and work package C record the decision.
- The gate command exists and its stages are known; one stage has a recorded baseline red that belongs to a different baseline commit, so it must be re-measured rather than inherited.
- No production code changes and no new test is required.

## 3. Current implementation evidence

**E007's two citations name files that do not define their symbols.**

- `plans/closure/closure-evidence-completion-corrective/007-status.md` §5 and its `## Source verification` line cite `crates/codegg-tui/src/commands/sessions.rs::dto_to_message`. `dto_to_message` is defined at `crates/codegg-core/src/protocol_conversions.rs::dto_to_message`; `commands/sessions.rs` calls `dtos_to_messages`.
- The same two places cite `crates/codegg-protocol/src/projection/dto.rs::PartData`. That module exists but does not contain `PartData`; the symbol is `crates/codegg-protocol/src/dto.rs::PartData`.

**E003's citation names a caller, not the definition.**

- `plans/closure/closure-evidence-completion-corrective/003-status.md` §5 and its `## Source verification` line cite `src/core/daemon_projection.rs::projection_snapshot_for_session`. The function is **defined** in `src/core/daemon_refresh.rs::projection_snapshot_for_session` and only **called** from `src/core/daemon_projection.rs`.

**E007's criterion 1 is a wording condition, not missing evidence.** The record's §5 states it: `dto_to_message` is a serde round-trip between structurally identical part types, so a typed `CoreResponse::SessionMessages` cannot carry a part the conversion rejects; the reachable producer of the same user-visible outcome is the client decode error that `transcript_load_error_message` classifies. The plan's §8 still asks for "a conversion failure", so the criterion cannot be met as worded without either amending the plan or leaving the record's "not met as worded" standing. The owner has not chosen.

2026-12-05 (decision — branch (i)): the owner chose branch (i), so the paragraph above records the tree as it stood before the decision. `plans/implementation/closure-evidence-completion-corrective/007-run-survival-and-transcript-guards.md` §8 now carries `### Correction 1 (2026-12-05)`, which quotes the superseded §8 and §10 sentences verbatim and names the reachable producer, and `plans/closure/closure-evidence-completion-corrective/007-status.md` records the decision with criterion 1 reading Met and its header `closed`. Branch (ii) — keeping the plan and the record's "not met as worded" — is recorded in the record as not chosen. The conversion branch is still not claimed as exercised.

**The gate's earlier result is recorded and its attribution is not this baseline.** `plans/closure/session-panel-information-and-snippet/004-status.md` carries a dated block describing a full run: quick green, clippy green, the sandbox helper built, `cargo nextest run --workspace --locked --profile ci` at 18,727 passed (1 leaky) and 12 skipped, and the bounded feature pass red on two `lsp_completion_trajectory` tests attributed to baseline `1c40b84cb`. This tree's baseline is `612a575c1`, so the attribution is a claim about a different commit until it is re-measured here.

**The receipts tree is large and partly cited.** `plans/closure/session-panel-information-and-snippet/receipts/` measures 302 MB; three directories hold 95 MB, 95 MB and 97 MB. `receipts/p001-session-frame-20261205T073518Z-68678.json` embeds absolute paths into `receipts/p001-session-run-20261205T073518Z-68678/` (its `workspace`, `home`, `daemon` and `data`), so that directory is cited evidence, not scratch. A guard's self-test that copies the tree pays for all of it — that cost is a guard-design question and is out of scope here.

## 4. Invariants that must not regress

- A dated correction block quotes the old text and the new text. No historical paragraph is rewritten, and no record is re-stamped with a verification date it did not earn.
- A symbol is cited by path and symbol, not by line number, and the path must be the one that defines it.
- An acceptance criterion is never re-worded to make itself pass. Only the owner may amend the plan's wording, and the amendment carries a dated block quoting the superseded sentence.
- A cited receipt path is never deleted to save space.
- The comment-budget and legibility ratchets are never raised, and neither bank mode is run as a shortcut.
- Registry rows stay under the legibility baseline's `registry_longest_row`.

## 5. Scope

### In scope

- the three citation corrections;
- the E007 criterion-1 wording decision, recorded with both branches;
- `CARGO_BUILD_JOBS=2 scripts/verify.sh full` from the final tree, with its stages reported separately;
- the receipts measurement and the no-delete rule.

### Explicitly out of scope

- any production or test change;
- pruning, moving or rewriting a receipt;
- fixing a guard's tree-copy cost;
- fixing a baseline-red LSP test.

## 6. Required production changes

None, in code or in tests.

### Core/domain

None.

### Storage and migrations

None.

### Protocol and DTOs

None.

### Runtime and concurrency

None.

### Frontend or operator surface

None.

### Security and authorization

None.

### Documentation and static guards

- the two records' dated blocks;
- the E007 plan's §8 **only** under the owner's branch (i), as a dated correction;
- no guard is edited.

## 7. Ordered work packages

### Work package A — E007's two citations

Intent: the record's citations resolve to the symbols they name.

Required changes:

- append a dated block to `007-status.md` §5 quoting the old sentence and the corrected one, for both `dto_to_message` and `PartData`;
- append a note to the `## Source verification` line stating what was re-checked and when, without restating the whole list.

Acceptance evidence:

- the corrected names appear with their defining paths, and a reader can resolve each one.

### Work package B — E003's citation

Intent: the record names the definition site and, separately, the call site.

Required changes:

- append a dated block to `003-status.md` §5 quoting the old attribution and the corrected one;
- the `## Source verification` line gains the same note rule as work package A.

Acceptance evidence:

- the record cites `src/core/daemon_refresh.rs::projection_snapshot_for_session` as the definition and `src/core/daemon_projection.rs` as the caller.

### Work package C — E007 criterion 1's wording

Intent: the criterion's status is decided by the owner, not by an editor.

2026-12-05: decided — branch (i). The plan's §8 amendment and the record's Correction 1 are already written: both branches are named there, the chosen one is (i), and the third required change below was performed by the owner's amendment rather than by this milestone. The registry row named in the acceptance evidence carries the same word after the same pass, so this work package is discharged: branch (i) is recorded in the plan, in the record and in `plans/registry.md`.

Required changes:

- record both branches verbatim in the record's §5: branch (i) amend `007-run-survival-and-transcript-guards.md` §8 with a dated correction naming the client-decode producer, so the criterion can be read as met; branch (ii) leave the plan and keep the record's "not met as worded".
- if the owner has not chosen, stop and report: this plan does not choose for them.
- under branch (i), the plan's §8 gains a dated block that quotes the superseded sentence and names the producer; no other sentence in the plan changes.

Acceptance evidence:

- the record states the chosen branch and its consequence for criterion 1, and the registry row states the same word.

### Work package D — The final gate

Intent: the tree's own result, with each stage reported separately and every baseline attribution re-measured.

Required changes:

- run `CARGO_BUILD_JOBS=2 scripts/verify.sh full` from the final tree and keep the log;
- report the quick tier, clippy, the sandbox-helper build, the nextest sweep's counts and the bounded feature pass separately;
- if the bounded feature pass is red on the two `lsp_completion_trajectory` tests, re-measure the attribution at `612a575c1` before repeating the `1c40b84cb` claim; a red stage is recorded as a finding, not repaired here.

Acceptance evidence:

- the log's tail with each stage's exit, the nextest counts, and the re-measured baseline result for any red test.

### Work package E — The receipts measurement

Intent: record the size and the rule, and delete nothing.

Required changes:

- record the 302 MB measurement and the three directory sizes;
- record the rule: before any prune, resolve every reference to the directory in `plans/` (the frame JSON embeds absolute paths), and a cited directory is evidence;
- name the guard-cost question as out of scope with a pointer to the guard that pays it.

Acceptance evidence:

- the measurement and the rule in the record or the roadmap's evidence note; no file removed.

## 8. Failure, cancellation, restart, and contention semantics

- **A gate stage that fails for a baseline reason.** Re-measure at this tree's baseline and record both results. Never inherit an attribution from another commit.
- **A partially run gate.** Report it as partially run with the stage names. Do not describe a stage that was skipped as green.
- **A correction that would change meaning.** Stop: a citation fix quotes and points, it does not reinterpret the paragraph.
- **An absent owner decision.** Work package C stops; A, B, D and E proceed independently. 2026-12-05: the owner chose branch (i), so this bullet cannot trigger and the other work packages were never gated on it.

## 9. Compatibility and migration

None. Plan and record text only.

## 10. Required tests

No new tests. The guards are the checkable surface:

```bash
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
python3 scripts/check_doc_budget.py
python3 scripts/check_adr_integrity.py
python3 scripts/check_first_party_skills.py
python3 scripts/check_comment_budget.py
python3 scripts/audit_legibility.py
```

## 11. Required verification commands

```bash
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
CARGO_BUILD_JOBS=2 scripts/verify.sh full
python3 scripts/audit_legibility.py
python3 scripts/check_comment_budget.py
```

## 12. Documentation updates

- `plans/closure/closure-evidence-completion-corrective/003-status.md` — a dated block.
- `plans/closure/closure-evidence-completion-corrective/007-status.md` — a dated block, and the criterion-1 branch under the owner's decision.
- `plans/implementation/closure-evidence-completion-corrective/007-run-survival-and-transcript-guards.md` — only under branch (i).
- `plans/registry.md` — the E003 and E007 rows, and the corrective's summary rows.

No `docs/`, `architecture/` or skill change: no user-facing fact moves.

## 13. Acceptance criteria

1. Each of the three cited symbols resolves at the path the record names.
2. Each correction is a dated block that quotes both texts; no paragraph is rewritten.
3. E007's criterion 1 carries the owner's chosen branch, or the record still says "not met as worded" and work package C is reported as awaiting the decision.
4. `verify.sh full` is run on this tree and each stage's result is reported separately.
5. Any red baseline test is re-measured at `612a575c1`, and the result is recorded whether or not it agrees with the earlier attribution.
6. The receipts measurement and the no-delete rule are recorded, and no receipt file is removed.
7. The comment-budget and legibility guards exit 0 with no ceiling raised.

## 14. Stop conditions

The agent must stop and report rather than improvise when:

- a correction would require reinterpreting the paragraph rather than re-pointing it;
- the owner has not chosen the E007 branch — do not pick one, and do not amend the plan (2026-12-05: chosen, branch (i); the guard stays because a later handoff must still never re-word a plan on its own authority);
- `verify.sh full` fails in a stage this work did not touch: record it as a finding and do not "fix" it here;
- a gate failure suggests deleting, ignoring or narrowing a test;
- a prune looks necessary: stop, because a cited path may be inside it.

## 15. Closure evidence required

- the diff of each dated block, with both texts;
- the E007 branch and the record's sentence for it;
- the full-gate log with each stage's exit and the nextest counts;
- the re-measured baseline result for any red test;
- the receipts measurement and the rule;
- the guard results.

## 16. Handoff notes

- `tools.edit` fails when an anchor occurs twice (a bare `## Source verification` appears in every record): append record tails by redirection or anchor on a unique sentence.
- Do not re-stamp a `## Source verification` line you did not re-check; add a new dated note instead.
- The registry's legibility metric is `registry_longest_row`; new rows must stay under the recorded value, and the ratchet may only fall.
- `verify.sh full` caps build jobs and runs nextest with profile `ci`; expect tens of minutes, and do not run it concurrently with another workspace build.
- The receipts tree is 302 MB. Any command that copies the tree will be slow; that is a fact to record, not a reason to delete evidence.
