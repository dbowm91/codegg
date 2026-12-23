# Workorder 9 Code Quality Milestone Q002 — Inline Comment Reduction

Status: active

Repository baseline: `b3189ce02`

Source roadmap:

- `plans/subsystems/workorder-9-code-quality-roadmap.md#milestone-q002--inline-comment-reduction`

Long-term requirements:

- `plans/003-planning-process.md`

Applicable ADRs:

- None. Comment-only and documentation changes.

Primary class: polish

## 1. Objective

Systematically review inline comments across `src/`, `crates/`, and `tests/` and remove stale, historical, planning-artifact, duplicated, and line-by-line narration while preserving safety, lint, guard-landmark, and non-obvious contract comments.

## 2. Why this milestone is ready

Q001 defines the house style and R8. The shared Rust-aware scanner gives current per-file comment counts, and the guard and legibility manifests are ratchets with sanctioned bank writers. Subagents can own disjoint file sets.

## 3. Current implementation evidence

- `python3 scripts/check_comment_budget.py` measures 146,258 comment lines across 1,566 files against a 146,269 ceiling.
- `python3 scripts/audit_legibility.py --check` records artifact lines 197 and history-narration lines 944.
- Top comments hotspots at baseline include `crates/codegg-tui/src/editor.rs` 3,666; `crates/codegg-tui/src/app/mod.rs` 2,771; `crates/egglsp/src/service.rs` 2,017; `crates/codegg-tui/src/commands/editor.rs` 1,921; `crates/codegg-protocol/src/core.rs` 1,868; `crates/egglsp/src/restart.rs` 1,533; and `crates/egglsp/tests/real_server_smoke.rs` 1,419.
- The nine `plans/` comment citations are removed in Q001; this milestone removes remaining artifact and history narration.

## 4. Invariants that must not regress

- No code token, string literal, test behavior, or runtime behavior changes.
- `// SAFETY:`, lint directives, guard landmarks, and contract comments remain truthful and sufficient.
- Comment budgets and legibility metrics only decrease; no ceiling rises.
- No scripted bulk deletion; every changed block is reviewed.

## 5. Scope

### In scope

- Manual comment removal and rewriting in the largest files across each Rust tree.
- A pass over all files with artifact or history-narration comment lines, using the scanner only to locate candidates.
- Removing commented-out code, append-only correction notes, duplicated architecture prose, and line-by-line narration.
- Banking `docs/comment-budget.toml` and `docs/legibility-baseline.toml` after all edits.

### Explicitly out of scope

- Behavior fixes, refactors, or code changes.
- Changing guard manifests by hand.
- Changing architecture documents except where a comment states a stale contract and the owning document needs a correction (record any such case instead).

## 6. Required production changes

### Core/domain, storage, protocol, runtime, frontend, security

None beyond comments.

### Documentation and static guards

- Apply the Q001 house style to every edited block.
- Preserve guard landmarks such as `c005-denial:` and any marker named by a `CONTRACT_LANDMARKS` list.
- Bank budgets only with `python3 scripts/check_comment_budget.py --bank` and `python3 scripts/audit_legibility.py --bank`.

## 7. Ordered work packages

### Work package A — Partitioned manual reduction

Intent:

Remove the bulk of stale and redundant comments with disjoint ownership.

Required changes:

- Run subagent workers on disjoint file sets: TUI editor and command tests; TUI app and state; remaining TUI source; `src/`; other `crates/`; and root tests plus remaining crates.
- Instruct each worker to read the block before editing, remove only comments, preserve safety/lint/contract/guard-landmark comments, and report files touched and before/after counts.
- Keep each worker out of commits, budgets, registry edits, and `scripts/verify.sh quick`.

Acceptance evidence:

- No overlapping file edits; each worker reports its before/after comment line counts.

### Work package B — Integrated measurement and bank

Intent:

Prove the reduction and lock it in.

Required changes:

- Re-run the scanner and legibility audit on the combined tree.
- If the target is met, run `python3 scripts/check_comment_budget.py --bank` and `python3 scripts/audit_legibility.py --bank`.
- Run `scripts/verify.sh quick` and focused tests for changed trees.

Acceptance evidence:

- At least 15,000 fewer comment lines and at least 80% fewer artifact/history lines than baseline; both banked manifests pass; quick passes.

## 8. Failure, cancellation, restart, and contention semantics

A worker that fails leaves its files partial; the root inspects the diff before rerunning or reassigning. Disjoint ownership prevents write contention. No background worker commits or banks.

## 9. Compatibility and migration

Comment-only changes preserve all code and public API. A comment whose contract is still needed is rewritten, not removed.

## 10. Required tests

### Focused unit tests

- Run affected crate unit tests when a worker removed a comment near macros, doctests, or guard landmarks.

### Integration tests

- `scripts/verify.sh quick`; `cargo check` on any affected target.

### Restart and recovery tests

Not applicable.

### Contention and cancellation tests

Not applicable.

### Security and negative tests

- `check_comment_budget.py --self-test` and `audit_legibility.py --self-test` remain green; R6 proves landmarks survived.

### Migration and compatibility tests

- Comment-budget and legibility checks pass before and after banking.

## 11. Required verification commands

```bash
python3 scripts/check_comment_budget.py
python3 scripts/audit_legibility.py --check
python3 scripts/check_comment_budget.py --bank
python3 scripts/audit_legibility.py --bank
python3 scripts/check_comment_budget.py --self-test
python3 scripts/audit_legibility.py --self-test
scripts/verify.sh quick
```

## 12. Documentation updates

- `docs/comment-budget.toml` through `--bank`.
- `docs/legibility-baseline.toml` through `--bank`.
- Closure record records measured before/after numbers and any preserved-comment exceptions.

## 13. Acceptance criteria

The comment corpus is at least 15,000 lines smaller; artifact and history-narration counts fall by at least 80%; no load-bearing comment or guard landmark is lost; banks are sanctioned; and quick passes.
