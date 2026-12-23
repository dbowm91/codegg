# Code Comments

The house style for Rust inline comments and the guard that keeps the comment
corpus from re-inflating. `scripts/check_comment_budget.py` enforces the
mechanically checkable rules; this document owns the intent.

## Default

Write code that names its own intent. Add a comment only for something the code
cannot state:

- a rule or invariant the code cannot enforce;
- a boundary or ownership fact a reader cannot derive locally;
- a failure mode or safety argument that looks impossible until explained;
- a short pointer to the document, RFC, or ADR that owns the reasoning.

A comment is not a second implementation narrative. Delete comments that restate
the next line, describe a block line by line, repeat the owning architecture
document, or record what the code used to do. If a stale comment contradicts
code, replace or delete it; never append a correction below it.

## Style

- Prefer one short sentence or phrase. State the current rule, not the change
  that introduced it.
- Keep public rustdoc short and contract-focused; do not narrate implementation.
- Cite an owning `architecture/*.md` document, RFC, or ADR by a short link when
  a reader needs the full contract. Do not add paragraphs explaining the link.
- Never cite a `plans/` path, milestone id, closure record, or section symbol in
  code. Git and the plan system hold that history.
- Preserve `// SAFETY:` comments and lint-directive justifications; they are
  load-bearing.
- Preserve any comment marker a guard greps for as a contract landmark.
- Prefer clearer code when a comment explains complexity caused by unclear naming
  or a long function.

## Guard

`scripts/check_comment_budget.py` scans `src/`, `crates/`, and `tests/` with the
shared Rust-aware scanner and enforces these rules against
`docs/comment-budget.toml`:

| Rule | Fails on |
|---|---|
| **R0** unreadable file | the guard could not read a file; a partial scan is never a pass |
| **R1** stale path reference | a comment names a repository path that does not exist |
| **R2** unresolvable doc pointer | a comment names an `architecture/` document or section that does not exist |
| **R3** oversized comment block | a comment block is longer than `max_block_lines` |
| **R4** comment budget | a file or the corpus exceeds its recorded ceiling |
| **R5** artifact reference | a comment cites a milestone id, closure term, or section symbol |
| **R6** lost guard landmark | a comment marker a guard greps for is gone from the tree |
| **R7** orphaned contract | an oversized block asserts a contract without naming its owner |
| **R8** planning-path citation | a comment names a `plans/` path |

**The budget is a ratchet, not a snapshot.** Every recorded value is a ceiling
derived from a measurement of the tree. The corpus may not grow past the
recorded total, and a reduction lowers the ceiling. The only writers of the
comment and legibility manifests are `python3 scripts/check_comment_budget.py
--bank` and `python3 scripts/audit_legibility.py --bank`; never hand-edit
`docs/comment-budget.toml` or `docs/legibility-baseline.toml`.
`docs/skill-budget.toml` is owned by `python3
scripts/check_first_party_skills.py --bank`.

## Scope

This policy applies to comments in Rust sources and `.inc` Rust fragments.
Prose in `architecture/`, `docs/`, and `plans/` follows its own documentation
rules; planning documents legitimately live in `plans/`.

## Source verification

Verified 2026-12-22 against `scripts/check_comment_budget.py` (R0–R8 and self-test), `scripts/rust_test_scan.py`, `scripts/audit_legibility.py`, `docs/comment-budget.toml`, `docs/legibility-baseline.toml`, and `docs/skill-budget.toml`.
