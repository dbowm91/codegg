# Command Hierarchy Milestone 005 — Top-Level Budget

Status: ready for handoff
Repository baseline: `cf2edc632` (2026-11-29)

Source roadmap: `plans/subsystems/command-hierarchy-and-completion-roadmap.md` §7.5

Long-term requirements:

- `plans/000-long-term-specification.md` — the command-catalog ownership clause.
- `plans/001-terminology-and-domain-model.md` — `### Command`.

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (accepted).

Primary class: **capability + polish**.

## 1. Objective

Prove and record that a bare `/` lists exactly the top-level commands — never a sub-command,
never a form — and record the measured top-level count after the families collapse, together
with the allowlist of hyphenated names that survive.

This milestone is **mostly measurement**. The rule it was written to implement is already true:
`resolve_in` returns `Resolution::Prefix { level: 0 }` for an empty token list, and M002's
acceptance criterion 2 already asserts it. What has never been done is measuring the level and
recording the survivors, which is what M006's guard needs as input.

## 2. Why this milestone is ready

- `crates/codegg-core/src/command_tree.rs`: `resolve_in` handles `tokens.is_empty()` by returning
  `Prefix` at level 0 over the roots, so a bare `/` is a level-0 listing by construction.
- `completion_rows` maps `slash_candidate_nodes()`, which is level-relative, so the popup shows
  the roots and nothing else at level 0.
- The count is measurable three ways (census, catalog, composer rows), and the arithmetic that
  predicts it is stated in §3.

## 3. Current implementation evidence

- 159 catalog identities; 160 `Builtin` composer rows; 167 composer rows in total.
- The nine migration families hold **80** rows, of which 74 are hyphenated (`/plugin` counts
  `/plugins`). Replacing 80 rows with 9 parents removes 71 identities:
  **159 − (80 − 9) = 88** before the review merge and the deletions outside the families. Treat
  88 as the predicted order of magnitude, not the acceptance number.
- Two counting methods already exist and disagree without either being wrong: the roadmap's
  first pass counts *builtin* rows split on a hyphen (84 hyphenated / 76 plain, 17 first
  segments); a re-measurement over *composer* rows counts 89 hyphenated over 19 segments, of
  which 74 are in the nine families and 15 are not (`/edit-*`, `/expand-all`, `/models-refresh`,
  `/review-change`, `/security-review*`, `/stop-observing`, `/subagent-send`, `/task-del`,
  `/tool-*`, `/tui-stats`). Quote the method with the number, always.

### 3.1 Measured after the consolidation (recorded 2026-12-02)

The top level holds **81** commands. Measured, not asserted:

```bash
python3 scripts/command_surface_census.py --json   # catalog_ids 81, composer_rows 81, builtin_rows 76
```

Three independent counts agree, which is why the number is trustworthy:

| Source | Count |
| --- | --- |
| `python3 scripts/command_surface_census.py --json` → `catalog_ids` | 81 |
| the same census → `composer_rows` | 81 |
| `codegg_core::command_tree::top_level().len()`, asserted in `command_tree.rs` | 81 |

The prediction above survived the arithmetic but was **two** off, and the direction is the
interesting half. Immediately before M003 the catalog held **89** identities (counted from
`git show HEAD:crates/codegg-core/src/command_catalog.rs | grep -c 'command_id:'`), one *above*
the predicted 88 — the prediction had excluded the review merge, and the merge cost one row,
not the one-and-a-bit the note implied. M003 then removed **eight net**: ten identities retired
(`/thinking`, `/agent`, `/task`, `/task-del`, `/tests`, `/edit-undo`, `/edit-reapply`,
`/edit-checkpoints`, `/tool-backends`, `/tool-contracts`) and two parents created (`/edit`,
`/tool`). 89 − 8 = 81.

The hyphenated survivors are five, each recorded in `docs/command-hyphen-allowlist.toml` with a
reason: `/expand-all`, `/review-change`, `/security-review`, `/stop-observing`,
`/subagent-send`.

## 4. Invariants that must not regress

- **I1 level 0 is the command set.** No form appears at level 0; no command appears inside
  another command's level.
- **I2 no curation.** The withdrawn `primary`/`extended` tier is not reintroduced: the top level
  is the command set, not a curated subset.
- **I3 alphabetical, deterministically.** `sort_nodes` orders case-insensitively with a stable
  tiebreak; the count milestone must not change ordering.
- **I4 the allowlist is a record, not a filter.** A surviving hyphenated name is listed; the
  guard (M006) enforces membership, this milestone produces the list.

## 5. Scope

**In:** the measurement, the level-0 assertion, the surviving-name allowlist, and the recorded
count with its method.

**Out:** the popup's ordering, wrapping, `Tab` and eight-row window (M002, closed). Any further
collapse — if the count disappoints, that is M003's or the consolidation workstream's scope, not
a new deletion list here. Group descriptions (M004's recorded polish).

## 6. Required production changes

None expected. The one case that would require a change: a command whose *default* form carries a
space, which would place a child segment at level 0 in the popup's root node. Verify none does;
the catalog's only spaced form literals are test fixtures. If one appears, fix the tree's root
summary rather than the command.

## 7. Ordered work packages

**WP1 — measure.** Intent: one number, one method. Acceptance: the top-level count recorded from
`top_level().len()` and cross-checked against the catalog and the census, with the three figures
and any difference explained.

**WP2 — assert level 0.** Intent: a test that would fail if a form ever appeared at level 0.
Acceptance: set equality between level-0 candidates and the catalog's command names, plus a test
that `resolve("/memory ")` is level 1 and not level 0.

**WP3 — the allowlist.** Intent: every surviving hyphenated top-level name, with a one-line
reason. Acceptance: the list is complete (count matches the census's hyphenated top-level count)
and each entry names why the hyphen is part of one name rather than a family boundary
(`/stop-observing` is not a form of `/stop`; `/models-refresh` is not a form of `/models`).

**WP4 — record.** Intent: the roadmap's §7.5 carries the measured number with its method.
Acceptance: §7.5 replaces 'roughly 84' with the measurement and the arithmetic that predicted
it.

## 8. Failure, cancellation, restart, and contention semantics

None. This milestone adds no runtime path and changes no execution behaviour.

## 9. Compatibility and migration

None. No id, form or key changes.

## 10. Required tests

- Level-0 set equality against the catalog's names.
- `resolve` over a parent with a trailing space returns level 1 with the parent's children.
- No catalog form contains a space at the root (guards the §6 case).
- Ordering: level 0 is alphabetical and stable across calls.

## 11. Required verification commands

```bash
python3 scripts/command_surface_census.py --json
cargo test -p codegg-core -- command_tree
cargo test -p codegg-tui -- completion
cargo test -p codegg-tui --test tui_render -- completion
cargo fmt --all -- --check
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/command.md` — the top-level rule and the measured count. `docs/tui.md` — what the
composer shows for a bare `/`. The roadmap §7.5 and §11; the registry.

## 13. Acceptance criteria

1. The top-level count is recorded with its method and the arithmetic that predicted it.
2. A test proves level 0 contains exactly the command names.
3. The hyphenated survivors are enumerated with a reason each, and the count matches the census.
4. No tier, no curation, no ordering change.
5. `scripts/verify.sh quick` exits 0.

## 14. Stop conditions

- **S1.** The count has not dropped, because M003/M004 did not land. Stop: the measurement would
  record the pre-collapse state and read as progress that did not happen.
- **S2.** A surviving hyphenated name turns out to be a family that M003 missed. Report it to
  M003; do not fold it here.
- **S3.** The three figures disagree in a way the method cannot explain. Report the three and
  stop — this milestone's whole product is a trustworthy number.

## 15. Closure evidence required

`plans/closure/command-hierarchy-and-completion/005-status.md`: the count with all three
measurements, the level-0 test, the allowlist, and `verify.sh quick` labelled local.
`conditionally closed` without hosted CI.

## 16. Handoff notes

The failure mode here is writing code. Everything this milestone asserts is already true in the
tree; the deliverables are a number, a test that would notice if that stopped being true, and a
list M006 can guard. An implementer who starts by editing the resolver has misread the state and
should re-read M002's acceptance criteria before touching anything.
