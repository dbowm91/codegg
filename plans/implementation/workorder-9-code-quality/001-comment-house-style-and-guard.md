# Workorder 9 Code Quality Milestone Q001 — Comment House Style, Skill and Guard

Status: active

Repository baseline: `b3189ce02`

Source roadmap:

- `plans/subsystems/workorder-9-code-quality-roadmap.md#milestone-q001--comment-house-style-skill-and-guard`

Long-term requirements:

- `plans/003-planning-process.md`

Applicable ADRs:

- None. This milestone adds no runtime contract.

Primary class: infrastructure

## 1. Objective

Codify the minimal Rust comment house style in one architecture document, add a matching on-demand skill indexed from `AGENTS.md`, and extend `scripts/check_comment_budget.py` with R8 rejecting repository `plans/` paths in Rust comments.

## 2. Why this milestone is ready

The existing guard already scans Rust and `.inc` comments with `scripts/rust_test_scan.py`, resolves paths, and has a self-test harness. The comment budget is measured, the first-party skill guard exists, and the architecture documentation count is measured by `scripts/measure_overview_counts.py`. No runtime interface or dependency is open.

## 3. Current implementation evidence

- `scripts/check_comment_budget.py` enforces R1 stale path, R2 unresolved architecture pointer, R3 oversized block, R4 budget, R5 planning artifact, R6 guard landmark, and R7 orphaned contract, then writes the manifest with `--bank`.
- `docs/comment-budget.toml` records a 146,269-line ceiling against 146,258 measured comment lines.
- `docs/legibility-baseline.toml` records `comment_artifact_lines` 197, `history_narration_lines` 944, and `agents_md_bytes` 25,265.
- `AGENTS.md` has 29 indexed skills and is exactly 25,265 bytes.
- `architecture/` holds 97 markdown documents.
- Nine Rust comments name a `plans/` path; all are in the hotspots listed by the Goal 3 orientation and are removed by this milestone.

## 4. Invariants that must not regress

- `// SAFETY:`, lint directives, guard landmarks, and contract comments remain truthful.
- Existing comment-budget ceilings may fall but never rise; skill and AGENTS budgets are not weakened.
- No Rust code changes in this milestone except comment removal.

## 5. Scope

### In scope

- `architecture/code_comments.md` with the comment contract and dated source verification.
- `.opencode/skills/code-comments/SKILL.md` with frontmatter, concise operational rules, `## See Also`, and a three-line `## Source verification`.
- One `AGENTS.md` skills-index row, with equivalent bytes trimmed so the file does not exceed 25,265 bytes.
- R8 in `scripts/check_comment_budget.py`, its docstring update, and self-test cases including anti-vacuity.
- Removal of the nine `plans/` comment citations.
- `architecture/overview.md` architecture-doc count 97 → 98 with a dated reconciliation note.

### Explicitly out of scope

- Any new runtime or protocol behavior.
- Any change to the comment-budget ceilings other than through `--bank`.
- A second comment lint or prose-quality judge.

## 6. Required production changes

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

- `architecture/code_comments.md` states the house style: default to no comment; code names intent; comments state only non-obvious contracts, invariants, reasons, safety, or short protocol links; never narrate history or planning, never describe code line by line, never append corrections to stale comments, cite a short current link or ADR only when needed, keep rustdoc on public items contract-focused, and preserve `// SAFETY:` and lint directives.
- `.opencode/skills/code-comments/SKILL.md` links `architecture/code_comments.md`, names the guard and sanctioned writers, and cites paths and symbols rather than line numbers.
- `scripts/check_comment_budget.py` adds R8: a comment span containing a `plans/<path>.md` path is rejected with an explanation to state the rule or cite the owning architecture document. Extend `artifact_patterns` or add a dedicated `PLAN_PATH_RE`; R8 must be load-bearing, so the self-test injects a `plans/` path, proves rejection, and proves the same comment passes with the pattern disabled.
- Remove all nine existing `plans/` comment citations by rewriting them to state the rule or dropping the obsolete reference, never by adding a new comment.
- `architecture/overview.md` updates the architecture-docs row to 98 and records the added document; run `python3 scripts/measure_overview_counts.py` and re-measure other rows.

## 7. Ordered work packages

### Work package A — Guide, skill and index

Intent:

Give contributors one small, authoritative rule set.

Required changes:

- Write `architecture/code_comments.md` and `.opencode/skills/code-comments/SKILL.md`.
- Add the skill row in `AGENTS.md`; trim equivalent non-factual words if needed to keep 25,265 bytes.
- Update the architecture count in `architecture/overview.md`.

Acceptance evidence:

- `python3 scripts/check_doc_budget.py`, `python3 scripts/check_first_party_skills.py`, and `python3 scripts/measure_overview_counts.py` pass.

### Work package B — R8 guard and citation removal

Intent:

Make planning-path citations mechanically impossible to reintroduce.

Required changes:

- Add R8 to `scripts/check_comment_budget.py` with self-test and anti-vacuity proof.
- Remove the nine existing Rust comments naming `plans/` paths.
- Run `python3 scripts/check_comment_budget.py --self-test` and then the check.

Acceptance evidence:

- The guard rejects an injected `plans/` comment, accepts the clean tree, and the self-test passes.

## 8. Failure, cancellation, restart, and contention semantics

A guard failure leaves the tree unchanged. A failed skill-index edit is corrected before the skill guard runs. No concurrent writer edits `AGENTS.md`, the new guide, or the guard during this milestone.

## 9. Compatibility and migration

No runtime compatibility change. Existing comments using `plans/` paths are migrated in the same change as R8; no allowlist is added.

## 10. Required tests

### Focused unit tests

- `check_comment_budget.py --self-test` proves R8 rejection and anti-vacuity.

### Integration tests

- `check_comment_budget.py` passes on the full tree.
- `check_first_party_skills.py` and `check_doc_budget.py` pass.

### Restart and recovery tests

Not applicable; static guard and documentation only.

### Contention and cancellation tests

Not applicable.

### Security and negative tests

- R8 rejects a `plans/` path inside an `.inc` comment as well as a `.rs` comment.
- R8 accepts a short `architecture/*.md` link and an ADR ID used in a rule sentence.

### Migration and compatibility tests

- All nine existing planning-path comments are removed; no `[allowed_artifact]` exception is added for them.

## 11. Required verification commands

```bash
python3 scripts/check_comment_budget.py --self-test
python3 scripts/check_comment_budget.py
python3 scripts/check_first_party_skills.py
python3 scripts/check_doc_budget.py
python3 scripts/measure_overview_counts.py
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/code_comments.md` (new).
- `.opencode/skills/code-comments/SKILL.md` (new).
- `AGENTS.md` skills index and docs budget.
- `architecture/overview.md` count reconciliation.
- `scripts/check_comment_budget.py` docstring and R8.

## 13. Acceptance criteria

R8 rejects planning-path citations; the guide and skill exist, are indexed, and pass metadata checks; all nine existing citations are gone; the architecture-doc count matches measurement; and `scripts/verify.sh quick` passes with no new comment-budget violation.
