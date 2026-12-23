---
name: code-comments
description: Minimal Rust comment house style, planning-artifact removal, and the comment-budget guard in codegg
version: 1.0.0
tags:
  - comments
  - code-quality
  - rust
---

# Code Comment Skill

`architecture/code_comments.md` owns the house style. Use this guide when adding, reviewing, or deleting Rust comments; the guard is `scripts/check_comment_budget.py`.

## When to change a comment

1. Keep a comment only for a rule, invariant, boundary, failure mode, safety note, or short pointer that code cannot state. Preserve `// SAFETY:` and lint justifications, and guard landmarks named by a `CONTRACT_LANDMARKS` list.
2. Delete restatement, line-by-line narration, duplicated architecture prose, commented-out code, and history phrases such as "used to", "previously", "no longer", "the bug", or "regression". Replace a stale comment; never append a correction under it.
3. Remove any `plans/` path, milestone id, closure term, or section symbol from a comment. Name the owning `architecture/*.md` document, RFC, or ADR only when a short link carries the contract.
4. Prefer clearer code over a comment that explains unclear naming or an oversized function.

## Check and bank

Run the guard and its self-test before committing:

    python3 scripts/check_comment_budget.py --self-test
    python3 scripts/check_comment_budget.py
    python3 scripts/audit_legibility.py --check

After a reviewed reduction, bank with `python3 scripts/check_comment_budget.py --bank` and `python3 scripts/audit_legibility.py --bank`; never hand-edit `docs/comment-budget.toml` or `docs/legibility-baseline.toml`. `docs/skill-budget.toml` is banked by `python3 scripts/check_first_party_skills.py --bank`.

## See Also

- `architecture/code_comments.md` — authoritative comment contract
- `architecture/overview.md` — architecture index and deep-dive list
- `scripts/check_comment_budget.py` — R0–R8 guard and budget writer
- `scripts/audit_legibility.py` — artifact and history legibility ratchet
- `docs/comment-budget.toml` — comment ceilings

## Source verification

Verified 2026-12-22 against `architecture/code_comments.md`, `scripts/check_comment_budget.py`, `scripts/audit_legibility.py`, and `docs/comment-budget.toml`.
