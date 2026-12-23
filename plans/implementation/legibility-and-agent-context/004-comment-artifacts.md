# Legibility and Agent-Context Milestone Q004 — Comments State the Rule, Not Its History

Status: implemented
Repository baseline: `d32161e87`

Source roadmap: `plans/subsystems/legibility-and-agent-context-roadmap.md` §7
Long-term requirements: `plans/000-long-term-specification.md` §4.6
Applicable ADRs: none required. ADR-0045's rule that syntax is advisory is the one the exclusion list in §5 relies on; the ADR is cited, not amended.
Primary class: polish + invariant

## 1. Objective

An inline comment says what the code obeys. It does not say which milestone introduced the rule, what the code used to do, or which section of a plan asked for it. The tree reaches zero comments citing a milestone id, a closure or a section symbol, and a new one is rejected by a guard.

## 2. Why this milestone is ready

Depends on **Q001** (the ratchet that stops the corpus regrowing during the sweep) and on **Q003** (soft — both edit `src/context/`, `src/agent/` and `src/tool_advisor/`; the sweep measures the tree Q003 leaves). It must not be in flight with **Q005**, which may move the guard's wiring.

## 3. Current implementation evidence

Measured through `scripts/rust_test_scan.py` at the baseline — the same scanner the guard uses, because a regex scan misreads lifetimes as character literals and undercounts `tests/` by 76%.

- 143,139 comment lines across 1,580 Rust files.
- **5,501 comment lines in 825 files** cite a milestone id `[MCPQW]\d{3}`, an ADR, a `§` section, a closure, or a roadmap. Milestone ids alone account for **4,442**; section symbols 252; closures 228.
- **1,027 comment lines narrate history** ("used to", "previously", "the bug was", "no longer").
- Densest files: `crates/codegg-protocol/src/core.rs` 192, `src/core/daemon.rs` 162, `crates/codegg-tui/src/commands/editor.rs` 138, `src/tool_advisor/causal_frontier.rs` 131, `crates/codegg-tui/src/app/commands.rs` 97, `crates/codegg-tui/src/app/mod.rs` 94, `crates/codegg-core/src/session/schema.rs` 79.

Representative lines: `/// M004 append-only audit foundation: bounded query/page/export DTOs.` (`protocol/core.rs`), `// ── M006 unimpaired navigation, through the dispatch path ──` (`editor.rs`), `/// Presence and Observation M001: project-scoped ephemeral presence leases.` (`protocol/core.rs`).

## 4. Invariants that must not regress

- **A binding rule survives its identifier.** Where a comment says "ADR-0045 makes command syntax advisory", the sentence stays and the identifier goes only if the rule is stated in full without it. Where the citation *is* the rule ("see ADR-0045 for why syntax is advisory"), it stays.
- **No code is deleted with a comment.** This milestone deletes comment text; a comment that explains a non-obvious invariant is rewritten, never removed.
- **`docs/comment-budget.toml` is written only by `--bank`.** Trimming lowers the corpus; the bank records the lower ceiling. The manifest is never hand-edited and no ceiling is raised.
- **The guard change is an extension.** `check_comment_budget.py` gains R5; R1–R4 and their self-tests are unchanged, and R5's self-test proves the rule bites on an injected comment.

## 5. Scope

**In:** the 5,501 artifact lines, the 1,027 history lines, and the R5 rule with its self-test.

**Out:** comment mass as such (R4 owns it); prose in `architecture/` and `docs/` (Q006); skill prose (Q007); test names (a rename is only in scope where the name itself is a milestone id).

**Exclusion list, decided before the sweep and recorded in the closure record:** a comment that cites an ADR to state a binding rule keeps the citation. The audit named `src/tool/destructive.rs` and `src/tool/bash/policy.rs` as the shape; the sweep begins by classifying every ADR-bearing comment into "rule stated" (keep) and "history recorded" (rewrite).

## 6. Required production changes

### 6.1 The sweep, in tranches

One tranche per merged change, ordered by density, so a reviewer sees one class at a time:

1. `crates/codegg-protocol/src/core.rs`, `src/core/daemon.rs` — the two densest, and their identifiers are all in type and field docs.
2. `crates/codegg-tui/src/commands/editor.rs`, `crates/codegg-tui/src/app/` — the second densest group.
3. `src/tool_advisor/causal_frontier.rs`, `src/context/`, `src/agent/`.
4. `crates/codegg-core` — schema, audit instrumentation, authorization policy, approval.
5. `tests/` and the remainder.

Each tranche: rewrite the comment to the rule, or delete it when it only narrates. Where a doc comment loses its first line, the replacement must still say what the item is.

### 6.2 R5 in `scripts/check_comment_budget.py`

A comment span whose text matches `\b[MCPQW]\d{3}\b`, `\bclosure\b` or `§` fails, unless the span is recorded in `docs/comment-budget.toml` under a new `allowed_artifact` table keyed by `path` and a short ```@subject` digest — not by line number, which goes stale silently. The table starts empty and is a shrinking exception list, like the dialog-frame manifest.

ADR identifiers are **not** in R5's pattern. The tool cannot tell a rule from a history, and a rule the tool cannot make is not encoded.

### 6.3 History narration

Not guarded. It is a judgement, and "`no longer` accepted" is often the clearest way to state a rule. The 1,027 lines are reviewed in the same tranches and rewritten where the history is the point; Q001's metric records the count so it cannot silently balloon.

## 7. Ordered work packages

1. **W1 — classification.** Build the ADR-bearing exclusion list; record the count in each class.
2. **W2 — tranches 1–2.** Protocol, daemon, TUI editor and app.
3. **W3 — tranches 3–5.** The rest.
4. **W4 — R5.** The rule, the self-test, the manifest table.
5. **W5 — bank and close.** `--bank`, the full gate, the closure record.

## 8. Failure, cancellation, restart, contention semantics

None. No runtime path is touched. If a tranche reveals that a comment was the only record of a decision, stop that tranche and move the decision into the `architecture/` document that owns it — a comment is not a decision record.

## 9. Compatibility and migration

No wire, storage or config change. R5 adds a failure mode for new comments only; the tree reaches zero before the rule lands, so the rule never ships red.

## 10. Required tests

- **R5 self-test:** inject a comment naming a milestone and prove the guard rejects it; inject a comment naming an ADR in a rule sentence and prove it passes; inject an `.inc` file with an artifact comment and prove it is scanned (the class regex scanners miss).
- **Anti-vacuity:** emptying R5's pattern set must make the self-test fail.
- **Corpus:** `check_comment_budget.py` passes after the final `--bank`, and the recorded ceiling is lower than the baseline everywhere it was trimmed.

## 11. Required verification commands

```bash
python3 scripts/check_comment_budget.py
python3 scripts/check_comment_budget.py --self-test
python3 scripts/audit_legibility.py --check
scripts/verify.sh quick
scripts/verify.sh full
```

## 12. Documentation updates

- `architecture/testing.md` — R5 in the guard list, one paragraph: what it rejects and why ADRs are excluded.
- `AGENTS.md` — no new prose. If a line already describes the comment budget, its count is corrected by Q006, not here.

## 13. Acceptance criteria

1. A workspace scan for `\b[MCPQW]\d{3}\b`, `\bclosure\b` and `§` in Rust comments returns zero hits outside the (empty or shrinking) exception table.
2. `check_comment_budget.py --self-test` proves R5 rejects an injected artifact in both a `.rs` and an `.inc` file.
3. The ADR exclusion list is in the closure record with one line per entry.
4. The comment corpus is smaller than the baseline and the manifest was re-banked rather than hand-edited.
5. `verify.sh full` passes.

## 14. Stop conditions

- If rewriting a comment would lose a rule the code depends on, stop and move the rule to its owning `architecture/` document first.
- If R5 cannot be expressed without a line-number key, stop: a line-keyed allowlist goes stale silently.
- If a tranche's diff exceeds what one reviewer can read against the code, split it — this milestone's whole point is legibility, and an unreadable diff defeats it.

## 15. Closure evidence required

The before/after scan, the R5 self-test transcript, the re-banked manifest diff, the exclusion list, and the `verify.sh full` exit status.
