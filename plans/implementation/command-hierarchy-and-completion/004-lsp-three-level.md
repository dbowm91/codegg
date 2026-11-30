# Command Hierarchy Milestone 004 — LSP Three-Level Paths

Status: ready for handoff
Repository baseline: `cf2edc632` (2026-11-29)

Source roadmap: `plans/subsystems/command-hierarchy-and-completion-roadmap.md` §7.4

Long-term requirements:

- `plans/000-long-term-specification.md` — the command-catalog ownership clause.
- `plans/001-terminology-and-domain-model.md` — `### Command`.

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (accepted).
- `plans/adrs/ADR-0056-daemon-lsp-command-and-runtime-control-surface.md` (accepted).

Primary class: **capability**.

## 1. Objective

Give `/lsp` a second level: regroup the flat forms the consolidation milestone left behind
under group segments (`cache`, `repair`, `review`, `context`), so a three-segment path narrows
twice and runs. `/lsp cache clear` is the proof.

## 2. Why this milestone is ready

- **The resolver already has group semantics.** In `crates/codegg-core/src/command_tree.rs`,
  `insert_form_path` splits a form on whitespace and creates an intermediate node for each
  segment with `declared_form: false`; `resolve_in` returns `Resolution::Prefix` for an
  undeclared node with children and `Resolution::Exact` only for a `declared_form` node. A group
  is therefore a node that is not a form, which is exactly what a second level needs, with no
  schema change.
- **The popup and the composer already work at any depth** (M002): `slash_level`, the breadcrumb,
  `Tab`, wrap and alphabetical ordering are level-relative.
- **The effect table is keyed `(command_id, form)`**, so a re-spelling is a key move, not a new
  mechanism.

## 3. Current implementation evidence

After the consolidation milestone, `/lsp` is one id carrying **flat, one-token** forms:
`status`, `servers`, `capabilities`, `errors`, `root`, `restart`, `stop`, `cache-status`,
`cache-clear`, `context-diagnostics`, `repair-local`, `test-repair`, `cross-repair`,
`interface`, `impact`, `call-neighbors`, `review-file` — seventeen if D1 folded, ten if it
deleted. **Read that milestone's closure record; do not assume the count.**

This milestone re-spells a subset into two tokens: `cache clear`, `cache status`, `repair
local`, `repair test`, `repair cross`, `review file`, `context diagnostics` — and leaves the
singles (`status`, `servers`, `capabilities`, `errors`, `root`, `restart`, `stop`,
`call-neighbors`, `interface`, `impact`) at one token. The grouping is a naming decision
derived from the surviving list, not a fixed list in this plan.

**The `preview` group is withdrawn.** The roadmap's exit used to require `/lsp preview apply`.
The consolidation milestone deletes `lsp-preview`, `lsp-preview-apply`, `lsp-preview-clear`,
`lsp-preview-refresh` and `lsp-previews` as duplicate or unexecutable rows, so asserting the
preview path would resurrect five deleted rows — the one thing the delete-then-fold rule
forbids. If that milestone's record says the preview surface survived, re-derive the group from
what survived; do not restore the assertion.

**Groups carry no description, and that is a consequence, not an oversight.** An intermediate
node is built with `summary: ""`, and the popup maps an empty summary to no description. The
tempting fix — declare a form named `cache` so it can hold a summary — makes `/lsp cache`
resolve `Exact` with form `cache`, which has no effect row, so the census reports a new
unserved form. The plan accepts the empty group summary for this pass and records it as polish.

## 4. Invariants that must not regress

- **I1 a group is not executable.** No undeclared node may resolve `Exact`; the census's
  unserved count must not grow by a single form as a result of this milestone.
- **I2 no resurrection.** No form the consolidation milestone deleted reappears, in any
  spelling.
- **I3 every declared form is served or declared frontend.** A re-spelled form keeps its effect
  row under the new key.
- **I4 per-form kind and capability survive the re-spelling.**
- **I5 depth is unbounded but unexercised beyond three.** Nothing here requires a fourth token;
  a milestone that adds one needs its own proof.

## 5. Scope

**In:** `/lsp`'s form spellings and effect keys; the group map; the three-segment proof; the
census and manifest entries the re-spelling touches.

**Out:** every other command's forms. The renderer, the panel and the LSP service itself. Group
descriptions (recorded as polish). A `group` marker on `CommandForm` — if one is wanted, it is a
schema decision that belongs with a roadmap revision, not a side effect here.

## 6. Required production changes

**Catalog.** Re-spell the selected forms to two tokens. Nothing else about them changes: same
kind, same capability, same summary, same argument hint.

**Effect table.** Move the keys: `("lsp", "cache-clear")` becomes `("lsp", "cache clear")`.
`build_inner_request` matches on the form string, so an unmoved key is an unserved form.

**TUI.** Nothing, if the consolidation milestone already threads the resolved form into
`dispatch_builtin_command`. If it did not, that change is a prerequisite, not part of this plan.

## 7. Ordered work packages

**WP1 — read the survivor list.** Intent: the group map is derived from the closure record.
Acceptance: a table of every surviving form with its group, in this plan's §3 shape, appended to
the closure record.

**WP2 — re-spell and re-key.** Acceptance: every regrouped form serves under its new key and
  none serves under the old one.

**WP3 — the three-segment proof.** Intent: a frame showing two narrowing steps and the run.
Acceptance: `/lsp cache clear` narrows to `cache`, then to `clear`, then executes; the frame is
stored with the closure record.

**WP4 — census and manifest.** Acceptance: the census's unserved count is unchanged by the
re-spelling, and no exemption was added to make it so.

**WP5 — docs.** Acceptance: `architecture/command.md` shows the `/lsp` path shape.

## 8. Failure, cancellation, restart, and contention semantics

No runtime shape change. A stale frontend holding the flat spelling gets a typed refusal after
the catalog version bump — it is not silently re-routed. Contention: this milestone owns
`command_catalog.rs` and `daemon_commands.rs`; no consolidation writer may hold them, and it
must not run concurrently with any other milestone touching `/lsp`.

## 9. Compatibility and migration

The flat spelling existed only between two milestones in one release train, so it is not a
compatibility surface: no released build ever had `/lsp cache-clear` as a form. If the two
milestones do ship separately, the flat form is retired with **no alias**, per the roadmap's
corrected §8.

## 10. Required tests

- `resolve("lsp cache")` is `Prefix` at the group level, with the group's children as
  candidates — the assertion that a group is not executable.
- `resolve("lsp cache clear")` is `Exact` with form `cache clear`.
- A table-driven test over every regrouped form asserting `serves_form` under the new key.
- The old flat keys serve nothing (they are not forms at all).
- The popup at `/lsp ` lists groups and singles together, alphabetically.

## 11. Required verification commands

```bash
python3 scripts/command_surface_census.py --json                  # unserved must not grow
python3 scripts/check_command_catalog_ownership.py               # and --self-test
cargo test -p codegg-core -- command_catalog
cargo test -p codegg-core -- command_tree
cargo test -p codegg --lib daemon_commands
cargo test -p codegg-tui -- completion
cargo fmt --all -- --check
scripts/verify.sh quick
```

Reload coverage for the recorded frame comes from `scripts/verify.sh quick` plus the live TUI
screens; use the `tui-test` skill to capture the two narrowing steps rather than asserting them
from a unit test alone.

## 12. Documentation updates

`architecture/command.md` — the `/lsp` tree and the group-is-not-executable rule.
`docs/tui.md` — what the composer shows at a group level (no description). The roadmap §7.4 and
the consolidation addendum §7 M003's handoff note; the registry.

## 13. Acceptance criteria

1. `/lsp cache clear` narrows twice and runs, with a stored frame showing both steps.
2. A catalog assertion proves a three-segment form exists under `/lsp` whose leaf is served.
3. A group level resolves as `Prefix` and never as `Exact`.
4. The census's unserved count did not grow, and no new exemption was added.
5. `scripts/verify.sh quick` exits 0.

## 14. Stop conditions

- **S1.** The consolidation milestone did not land. Stop: this milestone regroups forms that do
  not exist yet.
- **S2.** Its closure record shows the preview surface survived and the roadmap's withdrawal is
  therefore wrong. Report and re-derive rather than restoring the old assertion.
- **S3.** A sub-command needs its own description at the group level. That is the `group`
  marker decision; stop rather than declaring executable forms to get a summary.
- **S4.** A re-spelling collides with an existing form path (`cache` already declared). Report
  the collision; do not silently pick one.

## 15. Closure evidence required

`plans/closure/command-hierarchy-and-completion/004-status.md`: the survivor-to-group table; the
re-keyed form list with served status; the two narrow frames; the census before/after;
`verify.sh quick` labelled local. `conditionally closed` without hosted CI.

## 16. Handoff notes

The whole milestone is one mechanism applied seventeen times: a node becomes a level when it is
not a form. Read `resolve_in` before writing anything — the distinction the plan relies on is
three lines of that function, and it is the difference between a group and a command that
silently does nothing.
