# Command Hierarchy Milestone 003 — Two-Level Family Migration

Status: ready for handoff
Repository baseline: `cf2edc632` (2026-11-29)

Source roadmap: `plans/subsystems/command-hierarchy-and-completion-roadmap.md` §7.3, §8

Long-term requirements:

- `plans/000-long-term-specification.md` — the command-catalog ownership clause.
- `plans/001-terminology-and-domain-model.md` — `### Command`.

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (accepted).
- `plans/adrs/ADR-0057-daemon-plugin-catalogue-ownership.md` (accepted) — the `/plugin` split this milestone must not re-litigate.

Primary class: **capability**.

## 1. Objective

Nine hyphenated command families become one visible name each with space-delimited
sub-commands: `/memory`, `/chat`, `/terminal`, `/shell`, `/plugin`, `/research`, `/skill`,
`/habit`, and `/lsp` — with `/lsp` already collapsed by the consolidation workstream and
nested later by M004. The leaf ids are **deleted**, not aliased. `BuiltinSlashAction` collapses
to one variant per parent, and the resolved form is passed into the dispatcher so the handler
keeps the operation it had.

**Three of the nine are renames, not folds.** No catalog id `plugin`, `skill` or `habit`
exists; the ids are `plugins` (`command_catalog.rs:2769`), `skills` (`:869`) and `habits`
(`:1417`). The owner's accepted decision is a singular parent, so this milestone **renames**
those three visible names and keeps each family's children as forms. A rename is user-visible
in a way a fold is not — `/plugins` stops resolving — so it is called out here rather than
left to be discovered in WP3.

## 2. Why this milestone is ready

- The schema supports it with no change: `CommandForm` carries `form`, `kind`, `capability`,
  `summary`, `argument_hint` and `argument_required`; the effect table is keyed
  `(command_id, form)`; `CommandExecute` already carries `(command_id, form, argument)`.
- `command_tree::insert_form_path` splits a form on whitespace and builds a node per segment, so
  a space-delimited form needs no new projection code.
- The completion half landed as M002: the popup completes the tree with `Tab`, wrapping,
  alphabetical order and a breadcrumb.
- The delete-then-fold ordering is recorded and the consolidation milestones are sequenced
  before this one, so the delete list it reads is still meaningful.

## 3. Current implementation evidence

Measured at this baseline:

- **159** catalog command names, of which **88** contain a hyphen.
- **80** rows across the nine families (74 of them hyphenated; `/plugin` contributes seven
  because `/plugins` sits beside its six children).
- **159** `BuiltinSlashAction` variants — one per command, which is what makes a family cost a
  variant per member.
- **Zero space-delimited forms in production.** The only form literals containing a space are
  test fixtures at `crates/codegg-core/src/command_catalog.rs` (`preview` / `preview apply`,
  the shorter/longer form pair). The tree's segment loop is therefore proven by tests and has
  never carried a shipped command: this milestone is its first production use, and 'it already
  works' is an assumption to test, not a reason to skip the test.
- `App::dispatch_builtin_command(action, argument)` takes no form. It must gain one, or the
  collapsed variant cannot tell `/memory list` from `/memory forget`.

**Rewrite cost, two measurements.** The roadmap's first pass prices the migration at **246**
in-repo references that type a hyphenated spelling. Re-measured by a different method — every
exact-quoted string literal matching `"/<word>-..."` in `src/`, `crates/`, `tests/` and
`examples/` — the tree holds **327** such references over **112** distinct names in **16**
files, concentrated in `crates/codegg-tui/src/command.rs` (134) and
`crates/codegg-core/src/command_catalog.rs` (105). The two figures are not corrections of each
other: 246 is the roadmap's count under its own method, 327 is a literal count that includes
strings no command owns (`/dev/null`-style paths are excluded by the pattern, but test fixture
names are not). Budget for the larger number and state which method the closure record used.

## 4. Invariants that must not regress

- **I1 one id per command.** No command id is a variant of another; after this milestone a
  family is one id with forms, and the guard fails if a leaf id survives.
- **I2 per-form kind and capability.** `/chat`, `/terminal` and `/plugin` are mixed-kind
  families; a form inherits nothing from its parent.
- **I3 no legacy spelling.** A deleted id resolves to `Resolution::Unknown`; there is no alias,
  no `legacy` field and no compatibility resolution window.
- **I4 every form executes or is declared.** A form that is neither served nor a declared
  frontend effect is a defect the census reports.
- **I5 no resurrection.** A name the consolidation addendum §4.3 deletes is not brought back as
  a form.

## 5. Scope

**In:** the eight families this milestone collapses (`/lsp` is the consolidation workstream's
by then), their effect-table keys, their `BuiltinSlashAction` variants, the dispatcher's form
parameter, the reference rewrite, and the guard's two new assertions.

**Out:** `/lsp`'s second level (M004). The top-level list rule (M005). `/agents`, whose five
forms already exist and are not hyphenated children. Any change to what a sub-command does.

## 6. Required production changes

**Catalog.** Delete the leaf descriptors; add forms to the parent. A mixed-kind family needs
`kind` set per form — this is the whole reason M001 moved `capability` onto the form, and a
parent whose own kind is `DaemonEffect` cannot host a frontend form.

**Effect table.** Move every key: `("memory_list", "")` becomes `("memory", "list")`. A key
left behind is an unserved form, and `serves_form` will say so.

**TUI.** Collapse the variants; change `dispatch_builtin_command` to take the resolved form and
thread it to the handlers that need it. Handlers that never depended on which member was typed
need no change beyond losing their variant.

**Guard.** Two assertions §7.6 also names: a command id that is a variant of another fails, and
a retired spelling that still resolves fails. Both are cheap and both are the mechanical form of
I1 and I3.

## 7. Ordered work packages

**WP1 — `/memory`.** Intent: the cheapest family — six rows, all served. Acceptance: `/memory
list`, `/memory forget`, `/memory consolidate` each build the request the old id built; the old
ids resolve to nothing.

**WP2 — `/research`, `/skill`, `/habit`.** Intent: the small families (4, 3, 2 rows). `/skill`
and `/habit` are the two renames from §1: `/skills` → `/skill`, `/habits` → `/habit`. `/habit`
depends on the consolidation workstream's M007 outcome for `/habit-dismiss`; if that form was
deleted there, `/habit` has one member and folds without it.

**WP3 — `/plugin`.** Intent: the third rename — `/plugins` → `/plugin` — carrying the six
`plugin-*` children as forms, following ADR-0057's kind split exactly. Acceptance: the four
served daemon forms and the two folded diagnostics resolve under `/plugin`; no kind changes;
`/plugins` no longer resolves.

**WP4 — `/terminal`.** Intent: mixed-kind, and the family where a mistake is most visible.
Acceptance: daemon forms serve, frontend forms carry declared actions, and `/terminal` still
opens the panel.

**WP5 — `/chat` and `/shell`.** Intent: complete the set. Acceptance: `/chat` carries its
reclassified refresh forms and `/chat-send`'s disposition from the consolidation plan; `/shell`
gains its parent if the consolidation milestone did not already create it.

**WP6 — the reference rewrite.** Intent: 327 literals, concentrated in two files. Acceptance:
no quoted reference to a deleted id remains outside a test that asserts it is gone; the
completion and `tui_render` families pass.

**WP7 — the two guard assertions.** Acceptance: `--self-test` rejects an injected variant id and
an injected resolving retired spelling.

## 8. Failure, cancellation, restart, and contention semantics

No runtime path changes: a form is resolved in the composer and executed as before. The one new
failure mode is a form the daemon refuses because its effect key was not moved — a typed
refusal, not a crash, and the census reports it before a user does.

Contention: this milestone owns `command_catalog.rs`, `daemon_commands.rs`, `command.rs` and
`app/mod.rs`. No consolidation writer may hold them. It also rewrites test fixtures across the
workspace, so it must not run while another writer is mid-change in a test family it edits —
the two TUI families named in the roadmap (security review, chat collaboration) are the
high-traffic ones.

## 9. Compatibility and migration

No compatibility surface. §8 of the roadmap originally said a retired spelling would resolve
for one release; that sentence was corrected on 2026-11-28 because an alias keeps the second
name alive in the resolver, which is the crowding the migration removes. The catalog version
bumps once (`version` is the counter a stale `CommandExecute` is refused against), and there is
no storage migration.

## 10. Required tests

- One request-equivalence test per fold (the built `CoreRequest`, not that a handler ran).
- Family shape: one id, N forms, alphabetical, each with a summary.
- Mixed-kind: `/terminal` and `/chat` carry both kinds in one family, proven by assertion.
- Retirement: every deleted id resolves to `Resolution::Unknown`.
- Multi-segment: at least one production form with a space resolves end to end — this is the
  tree's first shipping use, so it needs a test that would fail if `token_spans` stopped
  splitting.
- The two new guard assertions, via `--self-test`.

## 11. Required verification commands

```bash
python3 scripts/command_surface_census.py --json
python3 scripts/check_command_catalog_ownership.py               # and --self-test
python3 scripts/check_frontend_action_set.py
cargo test -p codegg-core -- command_catalog
cargo test -p codegg-core -- command_tree
cargo test -p codegg --lib daemon_commands
cargo test -p codegg-tui -- completion
cargo test -p codegg-tui --test tui_render
cargo fmt --all -- --check
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/command.md` — the two-level contract and the mixed-kind family rule.
`docs/tui.md` — the composer's level behaviour (already M002's) and the retired-spelling rule.
The roadmap's §7.3 and §8, the addendum's §4.3 `fold` rows, the registry.

## 13. Acceptance criteria

1. No catalog command id is a variant of another (guard-proven).
2. No retired spelling resolves (guard-proven, plus a test per retired id).
3. Every surviving form is served or a declared frontend effect.
4. One production form containing a space resolves end to end.
5. `scripts/verify.sh quick` exits 0.

## 14. Stop conditions

- **S1.** A family member's operation cannot be expressed as a form because the handler selects
  behaviour from the command *name* rather than its argument. Report it; that handler needs the
  form threaded first, and that is a separate bounded change.
- **S2.** Two members of one family declare different capabilities and the form cannot carry
  both (a single-value field where the operations need a set). Stop — the schema change is
  M001's territory and reopening it needs a decision.
- **S3.** The rewrite reaches a file owned by another in-flight writer. Serialize; do not
  resolve the conflict by keeping both spellings.
- **S4.** The consolidation milestone has not landed its deletions. Stop: folding first lets the
  delete list match nothing and the deletion silently stops happening.

## 15. Closure evidence required

`plans/closure/command-hierarchy-and-completion/003-status.md`: the family table before and
after with row counts; the request-equivalence output per fold; the retirement tests; the
measured reference count with its method; guard output including both new assertions;
`verify.sh quick` labelled local. `conditionally closed` without hosted CI.

## 16. Handoff notes

Start at WP1 even if a larger family is more interesting. `/memory` is six served rows, so a
fold that breaks the request fails a test with no classification question to argue about — and
the fold mechanism is identical in the six that fold. The other three (`/plugin`, `/skill`,
`/habit`) rename their parent first and then fold children beneath it (§1).

The one thing not to do is keep a leaf id alive 'for one release'. It is the cheapest-looking
choice in the milestone and the only one that fails the objective: the second name stays in the
resolver, the top level stays crowded, and M005's measured count does not move.
