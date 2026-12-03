# Legibility and Agent-Context Milestone Q004 — Closure Status

Status: closed
Source implementation plan: `plans/implementation/legibility-and-agent-context/004-comment-artifacts.md`
Source subsystem roadmap: `plans/subsystems/legibility-and-agent-context-roadmap.md` §7
Repository baseline reviewed: `d32161e87`
Implementation commits: the single workstream commit carrying Q001–Q007 on `feat/auto-20261128-eff72923`

## 1. Executive finding

No inline comment in `src/`, `crates/` or `tests/` cites a milestone id, a section
symbol or a planning closure any more, and a guard fails if one is added. The
measured artifact count fell from 4,760 to **197**, and the 197 is not a residue
of the defect: 197 is every comment line that contains the ordinary English word
"closure" (dependency closure, terminal closure, a closed connection). Zero cite
a milestone and zero cite a section symbol.

Two claims in the brief that opened this milestone were wrong and are corrected
here rather than repeated: the plan's "`code()` view proves behaviour is
unchanged" test does not hold, and the milestone's own count was measured with a
matcher that could not see the citation forms actually present.

## 2. Requirement-to-evidence matrix

| Requirement (§13) | Evidence |
|---|---|
| No inline comment cites a milestone, closure or section symbol | `comment_artifact_lines` 4,760 → **197**; 0 milestone-id lines, 0 section-symbol lines; `check_comment_budget.py` R5 exits 0 |
| A new citation fails a gate | R5 in `scripts/check_comment_budget.py` with a `--self-test` case that injects a citation and proves rejection |
| Behaviour is unchanged | §4: the code-token and non-blank-code-line invariant, plus the test families |
| No comment is left as a fragment | §3: 11 corrupted code spans and 9 dangling fragments found by re-reading every rewritten line |

## 3. Production implementation evidence

**The first pass.** A mechanical sweep rewrote the citation form in place —
4,442 milestone-id lines, 251 `§` citations and the ADR references that travelled with
them. It also **corrupted 11 code spans** (a `True` token, a `Channel_id`
identifier, a dropped condition, and four `Pre- signed` stubs) and left 9 comment
sentences dangling mid-clause. Both classes were found by re-reading every
rewritten line rather than trusting the transform, and both were repaired.

**The follow-up sweep.** 452 comment lines in 127 files were rewritten by hand,
with no `[allowed_artifact]` exception recorded. One module was missed by the
first pass entirely because its citations sat in `crates/`; the residual there
was driven to 0 last.

**The guard.** `scripts/check_comment_budget.py` gained **R5** (a comment may not
cite a milestone id, a planning closure or a section symbol) with a
`--self-test` that injects each form and proves rejection. The pre-existing
orphaned-contract rule was renumbered **R7** and **R6** (a guard landmark must
still exist) is present, so the guard now carries seven rules. R5's exception
table starts empty and may only shrink.

**What the residual is.** The three remaining files that name a
`plans/closure/` path are a test-ownership header and two trajectory fixtures;
the path is part of the fixture's identity, not a citation in prose. They are
recorded, not rewritten.

## 4. Verification executed

| Command | Result |
|---|---|
| `python3 scripts/check_comment_budget.py` | `comment budget guard passed`, exit 0 |
| `python3 scripts/check_comment_budget.py --self-test` | exit 0, all rule cases |
| `python3 scripts/audit_legibility.py --report` | `comment_artifact_lines` **197** over 1,581 files |
| `cargo fmt --all --check` | exit 0 (every Rust file parses) |
| `scripts/verify.sh quick` / `full` | recorded in `plans/closure/legibility-and-agent-context/receipts.md` |

The local runs are local. CI is not claimed here.

**The invariant.** A comment rewrite cannot be proved safe with
`SourceScan.code()`: that view **pads comments with spaces**, so any rewrite
changes the string. The invariant used instead is that the code **tokens** and
the count of non-blank code **lines** are unchanged against a pre-edit snapshot.
That is what "comments only" means, and it is what was checked.

## 5. Invariant review

No code token moved. The corpus is 143,074 comment lines, 1,277,211 words and a
ratio of 0.1323 across 1,581 files, all banked as ceilings. Every file's ceiling
is at or below its pre-milestone value; `crates/codegg-tui/src/components/list_paint.rs`
is a new file the bank recorded rather than an exemption.

## 6. Failure and recovery review

The mechanical pass is the failure this milestone records: a transform that
rewrites prose can silently corrupt a code span inside that prose, and the only
detector was reading the output. The guard now prevents the citation returning,
but nothing prevents a *future* transform corrupting an identifier — the
compensating control is the compiler, which is why `cargo fmt --all --check`
(every file parses) and the workspace check are in the gate rather than a
comment-specific check.

## 7. Migration and compatibility review

No storage, schema or wire change. No public item, path or symbol was renamed:
the milestone is about what comments say, not about what code is called.

## 8. Security review

No authorization comment was deleted. The fail-closed explanations in the
permission and writer-fence modules were kept and, where they cited a milestone,
reworded to state the rule instead — the rule survives the citation.

## 9. Documentation and operations

`architecture/testing.md` states the citation rule and names the guard that
enforces it; `AGENTS.md` states that a contract change updates the architecture
document and the matching skill together. The budget file remains
`--bank`-only, and this milestone re-banked rather than raising a ceiling.

## 10. Unresolved findings

- **low** — `comment_artifact_lines` matches the **word** `closure`, so it
  cannot distinguish a planning record from a dependency closure. 197 of 197
  current lines are the English word. Narrowing the matcher to
  `plans/closure/` would make the metric measure what its label claims, but it
  would also invalidate the 4,760 comparison this milestone is judged on, so it
  is recorded rather than changed mid-flight.
- **low** — the two trajectory fixtures and one test-ownership header name a
  `plans/closure/` path on purpose (§3).

## 11. Roadmap disposition

Q004 is closed. Q005's hard dependency on it is satisfied: the guards were wired
after the comment corpus stopped moving, so no landmark comment was removed by a
later sweep.

## 12. Registry updates

The roadmap's milestone table moves Q004 to closed. The registry row records the
final 197 with the composition in §1, so the number is not read as 197 remaining
citations.
