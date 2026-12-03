# Legibility and Agent-Context Milestone Q006 — Closure Status

Status: closed
Source implementation plan: `plans/implementation/legibility-and-agent-context/006-agents-md-and-architecture.md`
Source subsystem roadmap: `plans/subsystems/legibility-and-agent-context-roadmap.md` §7
Repository baseline reviewed: `d32161e87`
Implementation commits: the single workstream commit carrying Q001–Q007 on `feat/auto-20261128-eff72923`

## 1. Executive finding

`AGENTS.md` fits, and every claim left in it is reproducible. It went from
46,950 to **25,188 bytes** (3,156 words) with **7,580 bytes of headroom** under the
32,768-byte runtime budget, and the Skills index now starts at byte 2,828 with
all **27** skills present. The compression was not truncation: every restated
guard name, every count and every duplicated mechanism narrative was moved to
the document that owns it, and the two rules that had no owner were written into
theirs.

## 2. Requirement-to-evidence matrix

| Requirement (§13) | Evidence |
|---|---|
| At most 32,768 bytes | 25,188 measured by `wc -c` and by `check_doc_budget.py` |
| Every skill indexed inside the file | 27/27 rows, index offset 2,828 |
| Every count reproducible | the file states no guard count; it prints the derivation command instead |
| Architecture doc owns the guard detail | `architecture/testing.md` §"Guard catalogue" |
| A rule with no owner gets one | the approval-dialog queue rule added to `architecture/permission.md` |

## 3. Production implementation evidence

**Structure.** Five sections: `## Pointers first` (four-surface table, docs
index, Skills index with the symbol-not-line rule), `## Quick start`,
`## Layout`, `## Testing`, `## Guards`, `## Gotchas`. The Gotchas block
fell from 2,507 to 1,094 words.

**Corrections made while compressing** — each verified against the tree, not
assumed:

- The workspace has **19 members: the root plus 18 crates**. The file had
  omitted `crates/codegg-node-protocol`.
- The feature list named an `image` feature that does not exist and omitted
  `tui-test-support`. Both fixed.
- `### Command preflight is advisory` is owned by `architecture/permission.md`
  and was verified present there before the prose was cut.

**One rule gained an owner.** The approval-dialog queue rule — one approval on
screen, the rest queued; `show_permission_dialog` appends rather than assigns;
`close_dialog`'s `Dialog::Permission` arm requeues what is still mounted;
an answer path clears the fields before closing — existed only in `AGENTS.md`.
Deleting the sentence would have lost it, so it was written into
`architecture/permission.md` first. Its absence there was verified by search
before it was added.

**`scripts/check_doc_budget.py`** (new, wired into `verify.sh quick` and
CI) enforces the size, that the Skills index begins before the budget cut, and
that every `.opencode/skills/*/SKILL.md` has a row inside that section. The
completeness check is the one that used to fail silently: a new skill could be
added and its row forgotten while every other guard stayed green. Its
`--self-test` proves a fitting file, an exact-budget file, an oversized file, a
missing row, an index past the cut, and a missing section.

## 4. Verification executed

| Command | Result |
|---|---|
| `wc -c AGENTS.md` | 25188 |
| `wc -w AGENTS.md` | 3156 |
| `python3 scripts/check_doc_budget.py` | OK — 25188 / 32768, headroom 7580, index 2828, 27/27 |
| `python3 scripts/check_doc_budget.py --self-test` | all six cases behaved |
| `python3 scripts/check_first_party_skills.py` | passes |
| `python3 scripts/audit_legibility.py --check` | `agents_md_bytes` 25188 against a banked 46950 |
| `scripts/verify.sh quick` | recorded in `receipts.md` |

## 5. Invariant review

The file's job is to tell an agent what to do without exceeding the runtime
budget. Both halves now hold, and neither was bought by dropping a rule: the
guard detail moved to `architecture/testing.md`, the approval-queue rule moved
to `architecture/permission.md`, and the per-module traps stay in the skills
the file indexes.

## 6. Failure and recovery review

Not applicable: no runtime path changed. The one failure mode this milestone
owns is a skill added without an index row, and that is now a guard with a
self-test.

## 7. Migration and compatibility review

A reader of the old file loses the guard count and the long duplication
narrative. Both were already owned elsewhere; the file now points at them. The
`diff <(awk …) <(grep …)` derivation replaces the count so the number cannot
go stale in this file again.

## 8. Security review

No authorization or sandbox rule was deleted. The permission-queue rule that
governs how an approval answer resolves was *added* to its owning doc, and the
command-preflight advisory rule was verified present before its summary was cut.

## 9. Documentation and operations

`architecture/testing.md` gained a Guard catalogue: re-derivation, the
never-regex-scan-Rust rule, the comment and document budgets with their ratchet
discipline, the disposition manifests, the test-corpus guards, the generators,
the provider and projection families, the retained `ShareDialog` duplicate, and
the add-or-retire rule. `architecture/permission.md` gained the approval-queue
paragraph.

## 10. Unresolved findings

None at any severity. The file states no count, so a future change to the guard
set cannot make it stale.

## 11. Roadmap disposition

Q006 is closed. The file is now a control surface rather than an archive, which
is the roadmap's outcome for it.

## 12. Registry updates

The roadmap's milestone table moves Q006 to closed. No blocked plan names Q006.
