# Legibility and Agent-Context Milestone Q007 — Closure Status

Status: closed
Source implementation plan: `plans/implementation/legibility-and-agent-context/007-skills-and-registry.md`
Source subsystem roadmap: `plans/subsystems/legibility-and-agent-context-roadmap.md` §7
Repository baseline reviewed: `d32161e87`
Implementation commits: the single workstream commit carrying Q001–Q007 on `feat/auto-20261128-eff72923`

## 1. Executive finding

Every skill path resolves, and the registry is an index. The skill corpus fell
from **498,407 to 312,526 bytes** (−37.3%) and from 8,539 to 5,728 lines;
`tui/SKILL.md` fell from 1,997 lines to **634** and from 144,606 bytes to
**44,392**. Line citations went 370 → 0, orphan `:NNN` pointers 260 → 0, and
citations of the deleted `src/tui/` tree 113 → 0. The registry's longest table
row fell from 28,659 to **1,987** characters.

The milestone also **found three defects in the skills themselves**, which is the
reason it was worth doing as more than a size exercise — see section 3.

## 2. Requirement-to-evidence matrix

| Requirement (§13) | Evidence |
|---|---|
| Every skill path resolves | `check_first_party_skills.py` S3: 14 dead roots found, 0 remain |
| No line-number citation | `path:NNN` count 0; orphan `:NNN` count 0 |
| Verification logs are one line | 27 sections, each heading + blank + one dated line |
| The registry is an index | no table row over 1,987 characters; 15 long *paragraphs* left alone by design |
| A guard enforces the shape | S3/S4/S5 added with self-tests; `docs/skill-budget.toml` is the byte ratchet |

## 3. Production implementation evidence

**Citations.** Every `path:NNN` became path plus symbol, or path alone where
the prose already names the symbol. Symbols were verified against the cited
file before writing, so several stale line numbers were corrected in passing
(`resolve_source_roots_with_home` is at `registry.rs:67`, not the cited 249).

**Three defects found and fixed.**

1. **Ten sentences were truncated mid-clause** by an earlier compression pass —
   `and the palette matches the.`, `arrows move the cursor and.`,
   `so the text-authority guard is.`. These were ungrammatical content loss, not
   compression. All ten were restored from the baseline text, with one
   half-rule that had lost its definition.
2. `scheduler/SKILL.md` attributed `ProgramCallCache` to
   `src/scheduler/tool_program_executor.rs`; it is at
   `src/tool/program_cache.rs`.
3. `config/SKILL.md`'s See Also claimed
   `docs/dependency-maintenance.md` covers `serde_norway` pinning. That
   document contains no mention of serde. Corrected to what it does cover.

**A claim that did not survive audit.** The first pass reported "145 rules in,
145 rules out". Bullet counting does not support it: bullets were folded into
prose, a section became a table, and two headings were demoted, so 189 → 174
bullets is structural rather than loss. The claim is withdrawn here rather than
repeated. What replaced it is a spot probe of 12 rule topics by unique symbol,
each confirmed present.

**The registry.** No table row exceeds 1,987 characters (was 28,659). The 15
lines still over 2,000 characters are bullet paragraphs, which the gate does not
and should not cover. The full narrative each row carried is preserved in git at
`git show d32161e87:plans/registry.md`, and the file's preamble says so. A
`## Active now` table of 30 lines opens the file so the current state is legible
without reading the whole registry.

## 4. Verification executed

| Command | Result |
|---|---|
| `python3 scripts/check_first_party_skills.py` | exit 0 |
| `python3 scripts/check_first_party_skills.py --self-test` | exit 0, all seven rejections print |
| `python3 scripts/generate_builtin_agents.py --check` | all checks passed |
| `python3 scripts/audit_legibility.py --report` | `skill_bytes` 312526, `tui_skill_lines` 634, `registry_longest_row` 1987 |

## 5. Invariant review

A skill is an on-demand module guide. It must name the symbol that enforces a
rule and be verifiable against source. Both hold: every rule now names a symbol,
and S3 fails a path that does not exist. The mechanism narrative lives in
`architecture/tui.md`, which each skill links to, so the skill states the rule
and the architecture document explains it.

## 6. Failure and recovery review

The failure this milestone prevents is silent: a skill citing a directory that
no longer exists reads as authoritative and sends an agent to nothing. S3 now
rejects it, with one recorded exception — `architecture-review` cites
`plans/review_consolidated.md`, an output that skill writes rather than a
shipped file.

## 7. Migration and compatibility review

The 27 skills remain the same set with the same names and frontmatter. What
changed is what they say and how much of it. No skill was removed and no skill
was split.

## 8. Security review

No security guidance was deleted. The `security-hardening` and `permission`
skills keep their rules; their verification logs were collapsed to one dated
line each, which removes a history an agent does not need, not a rule.

## 9. Documentation and operations

`docs/skill-budget.toml` is new: a byte ratchet written only by
`check_first_party_skills.py --bank`. `assets/agents/README.md` gained the four
undocumented agent keys (`capability`, `selectable`, `subagent`, `default`)
and names the loader that reads them.

## 10. Unresolved findings

- **low** — 27 symbol-versus-path checks did not resolve under the audit
  harness. Most are artefacts of the harness (bare basenames in table cells
  inherit the directory from the first path on the line; cross-skill references;
  the placeholder `migrate_vN`; the cargo target name `tui_render`). Two were
  genuine drift and are fixed. The remaining classifications are judgement, not
  proof, and a symbol-presence check cannot catch a citation that points at a
  real file which merely *uses* the symbol.
- **low** — `agent/SKILL.md` says `wait`/`wait_group` clamp `timeout_ms` citing
  `agent_run_group.rs`, which defines `wait` but not `wait_group`. The
  constants are there and the wording is defensible; left as found.

## 11. Roadmap disposition

Q007 is closed. The **450-line cap was withdrawn** as a decision (D3): it was
reachable only by wrapping `tui/SKILL.md` at 186 columns, and context cost is
measured in bytes, not lines. The file is wrapped at 100 columns and gated by
`docs/skill-budget.toml` instead. A line cap that can only be met by widening
every line has been met and defeated at once.

## 12. Registry updates

The roadmap's milestone table moves Q007 to closed. `plans/registry.md`'s own
row for this workstream is updated in the same commit.
