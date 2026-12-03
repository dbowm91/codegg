# Legibility and Agent-Context Milestone Q007 — Skills and the Registry Are Lean

Status: implemented
Repository baseline: `d32161e87`

Source roadmap: `plans/subsystems/legibility-and-agent-context-roadmap.md` §7
Long-term requirements: `plans/000-long-term-specification.md` §12
Applicable ADRs: none. Skills are a discovered asset; their content and the planning index change, no rule they describe does.
Primary class: polish

## 1. Objective

Every path a skill names resolves, a skill states rules rather than the history of rules, and `plans/registry.md` is an index a reader can scan in one screen. These are the two artifacts an agent loads most often, and both currently cost context they do not repay.

## 2. Why this milestone is ready

Depends on **Q005** (soft): a skill that names a guard as a gate must name one that is actually wired, and Q005 decides which. It is independent of Q006 and shares no file with it — Q006 owns `AGENTS.md` and `architecture/`, this owns `.opencode/skills/` and `plans/registry.md`.

## 3. Current implementation evidence

**Skills**

- 27 skills, **498,407 bytes** of `SKILL.md` in total.
- **`tui/SKILL.md` is 1,997 lines / 144.6 KiB — about 29% of all skill bytes.** Its `## Other Invariants` section alone is 1,625 lines of per-incident narrative.
- **65 `src/tui/...` citations in `tui/SKILL.md` against a directory that does not exist.** The code moved to `crates/codegg-tui/`; every one of those citations is dead, and a worker following one finds nothing.
- Drifted `path:line` citations elsewhere: `agent/SKILL.md` (loop factory, `TurnPhase`, `MAX_ATTEMPTS`, the task action enum — one citation is 3 lines off, another 90), `config/SKILL.md` (`resolve_config_paths`), `human-shell/SKILL.md` (the `!` strip), `bus-projection/SKILL.md`, `util/SKILL.md` (a Cargo line), and the `skills/SKILL.md` body, which contradicts a correction noted at its own end.
- **Every skill ends in an accumulating `## Source verification` log**; `planning/SKILL.md` carries three dated passes, roughly 90 lines of history.
- `scripts/check_first_party_skills.py` validates frontmatter, uniqueness, relative links and the index row. It runs green on all of the above, because **it validates no claim**.
- `assets/agents/README.md` matches the ten `*.toml` files and the `explore`/`plan` descriptions are real, but the README's schema omits keys the live files carry (`capability`, `selectable`, `subagent`, `default`).

**The planning index**

- `plans/registry.md` is **1,678 lines and 143,323 words**, one table cell reaching **28,830 characters**, 127 rows over 2,000 characters, and one workstream name appearing ten times.
- The tree holds 2,728 files and 4.7 million words.
- Its own maintenance rule 10 says not to copy detailed milestone requirements into the registry. It does, at length.

## 4. Invariants that must not regress

- **No rule is dropped.** A skill's compression keeps every instruction that prevents a defect. Where a skill's rule is already stated in an `architecture/` document, the skill keeps the one-line rule and links it — it does not keep a second full copy.
- **The index stays complete.** 27 skill rows, one per directory; `check_first_party_skills.py` green throughout.
- **No registry row is deleted** whose status is not `closed`. Q007 moves narrative to the line's own roadmap or closure record and leaves a link.
- **A guard is not described as a gate unless it is wired.** After Q005, that statement is true; a skill that still names an unwired guard is corrected here.
- **Third-party skill discovery is untouched.** `.opencode/skills/` is this repository's own set; the discovery locations and precedence in `plans/000` §12.2–12.4 do not move.

## 5. Scope

**In:** all 27 `SKILL.md` files, `assets/agents/README.md`, `plans/registry.md`, and extensions to `check_first_party_skills.py`.

**Out:** `AGENTS.md` and `architecture/` (Q006); the product documentation under `docs/`; any new skill; the planning *content* — no milestone requirement is changed, only where its narrative lives.

## 6. Required production changes

### 6.1 Citations name a symbol, not a line

The recurring defect is `path:line`: the line moves, the document does not, and a passing metadata guard cannot see it. The rule for this milestone: **a skill cites a path and a symbol name** (`crates/codegg-tui/src/runtime/command_dispatch.rs`, `dispatch_tui_command`). A line number survives only where it identifies something a symbol cannot — a table row or a fixture — and is written as a range with the symbol beside it.

This one rule removes 65 dead citations and prevents the drift class from returning.

### 6.2 `tui/SKILL.md` to 450 lines

The 1,625-line `## Other Invariants` section is per-incident narrative. For each incident keep: the invariant, the symbol or guard that enforces it, and one line on what a violation looks like. Move the narrative to `architecture/tui.md` where the contract is owned — which is the same document Q006 is compressing, so the two milestones coordinate on that file and never edit it in the same change.

### 6.3 Verification logs become one line

Each skill ends with one dated line: `Verified <date> against <head>; re-verify the symbols this skill names before relying on a line number.` Nothing else. The history is in git.

### 6.4 Guard extensions

`check_first_party_skills.py` gains three checks, each with a self-test case proving it fires:

1. **Dead root.** A path prefix cited by a skill must exist as a directory or file. `src/tui/` fails; `crates/codegg-tui/` passes.
2. **Verification-log cap.** A `## Source verification` section longer than three lines fails.
3. **Bytes ratchet.** The total skill corpus is recorded in a manifest beside the existing comment budget and may not grow. Written by the guard's own `--bank`, never by hand.

### 6.5 The registry as an index

- Add an `## Active now` table at the top: one short row per active line — status, milestone, roadmap link, blocker — at most 30 lines, so the current work is one screen.
- Move each long row's narrative into the roadmap or closure record it already cites, and leave a two-line row naming the status and the link.
- Cap every row at 2,000 characters; a row that needs more is a sign the narrative belongs in the line's own document.
- Keep every section and every non-closed row.

### 6.6 `assets/agents/README.md`

Add the four undocumented keys, or state that the schema is deliberately partial and name the loader that owns it.

## 7. Ordered work packages

1. **W1 — citations.** The symbol rule, applied to all 27 skills; the dead-root and line-drift fixes fall out of it.
2. **W2 — `tui/SKILL.md`.** Structurally the largest cut; coordinate with Q006 on `architecture/tui.md`.
3. **W3 — the rest.** Verify logs to one line; each skill trimmed to its actionable share; the `skills/SKILL.md` body rewritten to match its own correction.
4. **W4 — guards.** Three checks, three self-test cases, wiring.
5. **W5 — registry.** The index table, the narrative moves, the row cap.
6. **W6 — close.** Ratchet banked, closure record.

## 8. Failure, cancellation, restart, contention semantics

None. Documentation only. Two workers must not edit `architecture/tui.md` concurrently (Q006 and W2); the plan assigns that file to Q006's pass and has Q007 move prose into it only after Q006's diff for the same section lands.

## 9. Compatibility and migration

Skill frontmatter, names and locations are unchanged, so discovery and precedence are unaffected. The registry keeps its path and its sections, so inbound links resolve.

## 10. Required tests

- `check_first_party_skills.py --self-test`: a skill citing a nonexistent root is rejected; a four-line verification log is rejected; an over-budget corpus is rejected; and each check passes on the corrected tree.
- A link check over every relative link in every skill, which the guard already performs.
- For the registry: no row over 2,000 characters, and the `## Active now` table lists every line whose status is `active`, `closing` or `blocked`.

## 11. Required verification commands

```bash
python3 scripts/check_first_party_skills.py --self-test
python3 scripts/check_first_party_skills.py
find .opencode/skills -name SKILL.md | xargs wc -c | tail -1
wc -l .opencode/skills/tui/SKILL.md plans/registry.md
awk 'length($0)>2000 {c++} END{print c+0}' plans/registry.md
scripts/verify.sh quick
```

## 12. Documentation updates

The skills and the registry are the update. `AGENTS.md`'s Skills index is unaffected by this milestone (it lists names, not contents) and Q006 owns the file.

## 13. Acceptance criteria

1. No skill cites a path that does not exist.
2. No skill cites a bare line number without a symbol beside it.
3. `tui/SKILL.md` is at most 450 lines; the total skill corpus is smaller and ratcheted.
4. No `## Source verification` section exceeds three lines.
5. `plans/registry.md` has no row over 2,000 characters, and current work fits one screen.
6. `check_first_party_skills.py` and its self-test pass.

## 14. Stop conditions

- If compressing a skill would drop a rule that prevents a defect, stop and move the rule into its owning `architecture/` document first.
- If a registry row's narrative has no owning document to move to, create the pointer only after naming where it goes; do not delete it.
- If `architecture/tui.md` is being edited by Q006 in the same change, stop and sequence.

## 15. Closure evidence required

The path-citation scan before and after, the three self-test transcripts, the skill byte total and `tui/SKILL.md` line count, the registry row-length distribution, and the closure record's list of where each moved rule now lives.
