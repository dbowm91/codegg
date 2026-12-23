# Workorder 9 Code Quality Roadmap

Status: closed 2026-12-22 — Q001–Q003 closed

Long-term references:

- `plans/002-long-term-roadmap.md#cross-phase-execution-rules`
- `plans/003-planning-process.md`

Related ADRs:

- None. This workstream changes comment and lint hygiene, not runtime contracts or authority boundaries.

## 1. Purpose and ownership boundary

This workstream implements Workorder 9 Goal 3: review and improve code quality, reduce inline comments and planning artifacts across the Rust corpus, and codify the comment house style as a guard and skill. It owns Rust comments, comment-budget and legibility ratchets, the new comment house-style guide and skill, and the local clippy cleanup named in Q003. It does not own behavior changes, protocol or config contracts, the legacy `bugs.md` findings, or any push or merge activity.

## 2. Work classification

### Invariants

- Comments never change runtime behavior; removing a comment leaves code identical apart from whitespace around it.
- `// SAFETY:` comments, lint directives, guard landmarks, and contract statements that code cannot enforce remain truthful.
- Comment and legibility budgets are ratchets: reductions are banked only through their sanctioned writers.
- A Rust comment never cites a `plans/` path or a planning artifact.

### Capabilities

- A contributor can read one short guide and load one skill to know the comment house style.
- A reviewer can run one guard that rejects new planning-path citations and stale or oversized comment mass.

### Infrastructure

- `architecture/code_comments.md` owns the comment contract.
- `.opencode/skills/code-comments/SKILL.md` carries the operational guide.
- `scripts/check_comment_budget.py` grows R8 for `plans/` citations with a self-test.

### Polish

- Inline comments across the repository become shorter, current, and focused on non-obvious contracts.
- The clippy failure and safe local warnings in the root library and `egglsp` catalog are removed without changing behavior.

## 3. Non-goals

- No push, merge, or CI workflow change.
- No behavior, protocol, config, or performance change.
- No scripted bulk deletion of comments; reductions are reviewed edits.
- No new dependency or runtime feature.

## 4. Current state

At baseline `b3189ce02`: the comment budget measures 146,258 comment lines across 1,566 files; nine Rust comments name `plans/` paths; the legibility baseline records 197 artifact lines and 944 history-narration lines; no `architecture/code_comments.md` or `code-comments` skill exists; `check_comment_budget.py` enforces R1–R7 but not `plans/` citations; `cargo clippy -p codegg --lib` fails on `src/node/unix.rs` and reports 19 warnings, plus one `egglsp` catalog warning.

## 5. Target architecture

The comment contract is one authoritative architecture document, mirrored by one skill indexed from `AGENTS.md`. The existing comment-budget guard enforces the mechanical subset: stale paths, unresolved doc pointers, block size, budgets, planning artifacts, guard landmarks, orphaned contracts, and planning-path citations. Manual reduction preserves only safety, lint, protocol, and non-obvious contract comments.

## 6. Dependency graph

```text
Q001 comment house style, skill, and guard
    |
    v
Q002 inline comment reduction
Q003 Rust quality cleanup
```

Q001 is interface-ready and independent of Q003. Q002 consumes Q001's guard and guide. Q003 is independent of comment reduction except for disjoint file ownership.

## 7. Milestones

### Milestone Q001 — Comment house style, skill, and guard

Class: infrastructure.

Objective: codify the minimal inline comment style in `architecture/code_comments.md`, add the `code-comments` skill and `AGENTS.md` index row, and extend `scripts/check_comment_budget.py` with R8 rejecting `plans/` path citations while keeping existing budgets intact.

Dependencies: none hard.

Deliverable boundary: implementation plan 001; `architecture/code_comments.md`, `.opencode/skills/code-comments/SKILL.md`, `AGENTS.md`, `scripts/check_comment_budget.py`, `docs/comment-budget.toml` via `--bank`, `docs/skill-budget.toml` via `--bank`, `architecture/overview.md` architecture-doc count, and removal of the nine existing `plans/` comment citations; focused guard self-tests and `scripts/verify.sh quick`.

User or operator value: future agents and reviewers get one concise rule set and a mechanical guard that prevents planning-path comment regrowth.

Exit conditions: the architecture doc and skill exist and are indexed; R8 rejects a `plans/` path in a comment and passes when R8's pattern is disabled; all nine existing comment citations are removed; budget checks and self-tests pass.

Deferred work: no automated prose-quality scoring; no new comment lint beyond planning-path rejection.

### Milestone Q002 — Inline comment reduction

Class: polish.

Objective: manually review and reduce inline comments across `src/`, `crates/`, and `tests/`, prioritizing the largest comment hotspots and every artifact or history-narration site, while preserving load-bearing comments.

Dependencies: Q001 interface (house style and R8 guard).

Deliverable boundary: implementation plan 002; reviewed comment edits across disjoint file sets using subagents; banked `docs/comment-budget.toml` and `docs/legibility-baseline.toml`; focused build, guard checks, and `scripts/verify.sh quick`. No behavior changes.

User or operator value: the repository carries less stale narration and planning residue in model context while keeping safety and contract information.

Exit conditions: at least 15,000 comment lines (over 10% of the baseline corpus) are removed; all nine planning-path comment citations are gone; artifact and history-narration line counts fall by at least 80%; comment-budget and legibility checks pass after bank; `scripts/verify.sh quick` passes.

Deferred work: a second reduction pass for remaining low-density files if the corpus is still above the next desired ceiling.

### Milestone Q003 — Rust quality cleanup

Class: polish.

Objective: fix the confirmed clippy loop error and safe local clippy warnings in the root library and `egglsp` catalog without behavior or performance regression.

Dependencies: none hard.

Deliverable boundary: implementation plan 003; `src/node/unix.rs`, `src/core/daemon_repos.rs`, `src/debug/manager.rs`, `src/core/transport/daemon_socket.rs`, `src/tool/deterministic.rs`, `src/tool/task.rs`, `crates/egglsp/src/catalog.rs`, and focused tests/checks. Structural lints that require API or allocation changes are recorded as deferred unless they can be fixed locally with evidence.

User or operator value: `cargo clippy -p codegg --lib` compiles cleanly and local lint noise no longer hides real defects.

Exit conditions: the loop error and named safe warnings are fixed; focused library tests pass; `cargo clippy -p codegg --lib` no longer errors; remaining deferred warnings are recorded; `scripts/verify.sh quick` passes.

Deferred work: deprecated `AsyncFd::new` migration, large-`Err` boxing, and argument-count refactors when they require contract or allocation changes.

## 8. Cross-cutting requirements

- No behavior or performance regression; comment-only edits and local lint fixes must preserve runtime semantics.
- No weakened tests, guards, sandboxing, authority checks, budgets, or ratchets.
- Documentation and skills carry a dated `## Source verification`; skills cite path and symbol, never line numbers.
- Local-only work: no push or merge.

## 9. Verification strategy

Each milestone runs its focused guard/tests first, then `scripts/verify.sh quick` on the combined tree. Q002 additionally measures the corpus before and after with `scripts/check_comment_budget.py` and `scripts/audit_legibility.py`. Behavioral risk is limited to Q003's local lint fixes and is covered by the affected crate tests and `quick`.

## 10. Risks and decision points

- Comment removal can delete a guard landmark or load-bearing contract: preserved markers and guard self-tests catch this.
- Broad edits can overlap: subagents own disjoint files; only the root banks budgets and commits.
- Structural clippy warnings can change allocation or public signatures: those are deferred unless safely local.

## 11. Completion definition

Q001–Q003 are closed with closure records under `plans/closure/workorder-9-code-quality/`, the comment guard and skill pass, the reduced budget is banked, clippy no longer errors on the root library, and `scripts/verify.sh quick` passes.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| Q001 | closed 2026-12-22 | `plans/implementation/workorder-9-code-quality/001-comment-house-style-and-guard.md` | `plans/closure/workorder-9-code-quality/001-status.md` | none |
| Q002 | closed 2026-12-22 | `plans/implementation/workorder-9-code-quality/002-inline-comment-reduction.md` | `plans/closure/workorder-9-code-quality/002-status.md` | none |
| Q003 | closed 2026-12-22 | `plans/implementation/workorder-9-code-quality/003-rust-quality-cleanup.md` | `plans/closure/workorder-9-code-quality/003-status.md` | none |
