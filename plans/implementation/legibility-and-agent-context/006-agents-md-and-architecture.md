# Legibility and Agent-Context Milestone Q006 — `AGENTS.md` Fits and Is True

Status: implemented
Repository baseline: `d32161e87`

Source roadmap: `plans/subsystems/legibility-and-agent-context-roadmap.md` §7
Long-term requirements: `plans/000-long-term-specification.md` §4.6
Applicable ADRs: none. The document states rules other documents own; no rule changes, only where it lives and whether it is accurate.
Primary class: polish + invariant

## 1. Objective

`AGENTS.md` is at most 32,768 bytes — the size at which the runtime stops passing it to an agent — every count in it is reproducible by a command it names, and the Skills index is inside the part that survives.

## 2. Why this milestone is ready

Depends on **Q005** (soft): Q005 stabilises the guard counts this document states. Nothing else blocks it.

## 3. Current implementation evidence

- **Size:** 46,950 bytes, 6,127 words, 677 lines. The project-instruction budget is 32,768 bytes, so **14,182 bytes are cut**.
- **Where the cut lands:** line 472, mid-sentence in the build-quota bullet. Lost: the last 194 non-blank lines of `## Gotchas` — the ToolBroker boundary, the daemon singleton, the AssetRegistry double-join trap, the upgrade co-update rule, the human `!cmd` staging, `virtual:<name>` routing — and the **whole `## Pointers` section**, which holds the four-surfaces table, the `docs/` index and the **27-row Skills index** that `check_first_party_skills.py` requires every skill to appear in and the surviving text tells the reader to consult.
- **False or stale claims:** quick runs 106 guards, not 99; CI runs 90, not 85; quick-only is 16, not 14 (the missing two are `check_lsp_service_identity.py` and `check_remote_trust_policy.py`); the workspace has 19 members, not 18, and omits `crates/codegg-node-protocol`; there is no `image` feature; `tui-test-support` exists and is unlisted; `## Automatic guards` says "the ten named above" over twelve bullets; the Gotchas token budget says "~5900 words" for a 6,127-word file.
- **Stale citations:** `provider_core.rs:1380` is 1382; `command_dispatch.rs:87` is 83; `src/skills/registry.rs:20` no longer holds the vendor join.
- **Duplicated rules:** relative-path resolution, the sync permission registries, advisory preflight, the ToolBroker boundary, the writer permit and shared-checkout profile, the toast disposition, and the test-assertion scanner are each stated here *and* in the owning `architecture/` document *and* in a skill.
- **Its own rule is violated:** `AGENTS.md` restates guard counts, word counts and match counts that `architecture/overview.md` is declared to own.

## 4. Invariants that must not regress

- **Every rule survives.** Compression moves a rule to its owning `architecture/` document and leaves a one-line statement plus a pointer. No rule is dropped because it was inconvenient to relocate.
- **The Skills index stays complete.** 27 rows, one per `.opencode/skills/<name>/` directory, and `check_first_party_skills.py` stays green.
- **The document stays a working document**, not an index of indexes: a worker reading it must still find the rules that prevent the defects this repository has actually shipped.
- **One home per rule.** After this milestone a rule is stated in full in exactly one place; `AGENTS.md` states what a worker must do and links the rest.

## 5. Scope

**In:** `AGENTS.md`; the `architecture/` documents that receive moved prose; one new guard; the `docs/` index if it moves.

**Out:** `README.md` and `CONTRIBUTING.md` beyond a stale-citation fix; the plans corpus (Q007); the skills (Q007); any change to a rule's substance.

## 6. Required production changes

### 6.1 Restructure before compressing

Order matters: compress first and the material is gone before it has a destination.

1. Move `## Pointers` — the four-surfaces table, the `docs/` index and the Skills index — **above** `## Quick start`. A reader who needs a skill before reading about guards must not have to reach the end of the file to find it.
2. Move each duplicated rule's full statement into its owning `architecture/` document, and reduce the `AGENTS.md` copy to one sentence plus a link.
3. Delete every restated count. Point at `architecture/overview.md`.

### 6.2 Compress `Gotchas`

Target 900 words, from 2,509. Each bullet keeps: the rule, the symbol or path that makes it actionable, and the link. Incident narratives move to the owning architecture document — "two such arms shipped once and each killed ordinary turns" becomes a sentence in `architecture/agent.md`, where the recovery ladder is described.

### 6.3 Correct the false claims

Every number is re-derived by the command the document itself gives. Where a number cannot be reproduced by a command named in the document, it is deleted rather than corrected: a count nobody can re-derive is the defect.

### 6.4 A size guard

`scripts/check_doc_budget.py`: `AGENTS.md` at most 32,768 bytes, and the Skills index present above that byte offset. `--self-test` injects an oversized file and a missing index row and proves both rejected. Wired into `run_guards()` and CI — a file that silently grows past the budget is a defect no reader can see.

### 6.5 The `architecture/` corpus

Only the documents that receive moved prose, plus the four the audit measured as over-long: `tui.md` (9,574 lines), `lsp.md` (5,113), `storage-catalog.md` (3,342), `provider.md` (2,224). For each: keep the contract and current behaviour, move migration and benchmark narrative to `count_audit_history.md` or delete it, and state the target in the closure record. No target is a gate in this milestone; the byte budget is.

## 7. Ordered work packages

1. **W1 — move.** Pointers above Quick start; the Skills index above the byte cut. Prove it with the offset.
2. **W2 — dedupe.** One rule at a time, into its owning document.
3. **W3 — compress.** `Gotchas` to 900 words.
4. **W4 — correct.** Re-derive every count; delete what cannot be re-derived; fix the three stale citations.
5. **W5 — guard.** `check_doc_budget.py`, self-test, wiring.
6. **W6 — architecture pass.**

## 8. Failure, cancellation, restart, contention semantics

None. Documentation only.

## 9. Compatibility and migration

`AGENTS.md` is read by other harnesses as well as this one, so the file keeps its name, its location and its shape (headings a reader knows). No rule changes meaning; the byte budget is the only hard limit.

## 10. Required tests

- `check_doc_budget.py --self-test`: oversized file rejected; missing Skills index row rejected; exact-budget file accepted.
- `check_first_party_skills.py` green after the index moves.
- The derivation commands in §3 re-run, with the output recorded — that is the test for every count.

## 11. Required verification commands

```bash
wc -c AGENTS.md
awk '/^run_guards\(\)/,/^}/' scripts/verify.sh | grep -oE 'scripts/check[-_][a-z0-9_.-]+\.(py|sh)' | sort -u | wc -l
grep -oE 'scripts/check[-_][a-z0-9_.-]+\.(py|sh)' .github/workflows/ci.yml | sort -u | wc -l
python3 -c "import tomllib;print(len(tomllib.load(open('Cargo.toml','rb'))['workspace']['members']))"
python3 scripts/check_doc_budget.py --self-test
python3 scripts/check_first_party_skills.py
python3 scripts/check_comment_budget.py
scripts/verify.sh quick
```

## 12. Documentation updates

This milestone *is* the documentation update. It records in `architecture/overview.md` which counts are canonical, and in `architecture/testing.md` the doc budget.

## 13. Acceptance criteria

1. `wc -c AGENTS.md` is at most 32,768, and the Skills index begins before that offset.
2. Every count in the file is reproduced by a command named in the file; no count is present that cannot be.
3. No duplicated rule remains without a single owning document.
4. `check_doc_budget.py` is wired and its self-test passes.
5. `check_first_party_skills.py` passes.
6. The four over-long architecture documents have a recorded target and a stated cut, or a recorded reason they were left alone.

## 14. Stop conditions

- If a rule cannot be relocated without losing it, stop and ask: raising the budget is an owner decision, and silently dropping a rule is not.
- If the Skills index cannot fit above the cut alongside the rules, stop and propose the split (for example, a separate short file the document links) rather than cutting a rule.
- If a count cannot be re-derived by any command, delete it — do not correct it by hand.

## 15. Closure evidence required

The byte count, the offset of the Skills index, the derivation output for every count, the guard's self-test transcript, the `check_first_party_skills.py` output, and the closure record's list of where each moved rule now lives.
