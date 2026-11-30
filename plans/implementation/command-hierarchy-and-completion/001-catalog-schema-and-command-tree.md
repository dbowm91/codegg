# Command Hierarchy and Completion Milestone 001 — Catalog Schema and Command Tree

Status: draft — not ready for handoff
Repository baseline: `77f32ebe` (2026-11-28)

Source roadmap: `plans/subsystems/command-hierarchy-and-completion-roadmap.md` §7.1

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (accepted) — the
  catalog stays the single authority; the tree is a projection of it.
- `plans/adrs/ADR-0057-daemon-plugin-catalogue-ownership.md` — per-form capability is what
  keeps its split expressible after a merge.

Primary class: **infrastructure**.

## 1. Objective

Let the catalog express a hierarchy, and derive one shared projection that resolves typed
text to `(command_id, form, remaining_argument)`. No composer behaviour changes in this
milestone; the surface still lists flat rows.

## 2. Why this milestone is ready

No hard dependency. The catalog already keys its effects by `(command_id, form)` and
already carries an empty form for the bare command, so a space-delimited form needs no new
transport. The existing ownership guard proves catalog and registry agree today, so this
milestone adds fields to a consistent catalog rather than repairing one.

## 3. Current implementation evidence

- `CommandForm` carries `form`, `kind`, `argument_hint`, `argument_required`.
  `form` is already a string the daemon matches on, and `("network", "offline")` shows a
  non-empty form in production use.
- `capability` sits on `CommandDescriptor`. A command whose forms are of different kinds
  cannot express a per-form capability today, which blocks merging the mixed families
  (`/chat` frontend plus `/chat-send` daemon; `/terminal` plus `/terminal-show`;
  `/plugins` plus `/plugin-enable`).
- The effect table is a list of `(command_id, form)` keys, closed in both directions
  against the dispatch match arms by an existing test.
- `CommandExecute` carries `(command_id, form, argument)`; the frontend currently sends an
  empty form at almost every call site.
- There is no tree and no resolver anywhere in the workspace.

## 4. Invariants that must not regress

- The catalog remains the single definition; the tree stores no command data of its own and
  is derived from `the_catalog()` only.
- The effect table stays closed against the dispatch arms.
- The ownership guard stays green, including its `--self-test`.
- A form's wire key does not change for any command this milestone does not migrate, so no
  effect-table arm moves.

## 5. Scope

### In scope

- `CommandForm` gains `summary` and `capability`; `form` is documented as a space-delimited
  path whose empty value is the command itself. There is **no** compatibility-spelling
  field: the owner resolved D2 to no legacy support, so a retired name is deleted rather
  than aliased.
- A `codegg-core::command_tree` module: trie construction, level queries, resolution.
- Mechanical migration of every existing `CommandForm` literal to the new shape.
- Catalog version bump.

### Explicitly out of scope

- Any change to `crates/codegg-tui/`. The composer keeps its flat list this milestone.
- Merging or deleting any command. That is the sibling workstream and M003/M004 here.
- Any spelling retirement. No name is deleted here; M003 and M004 delete them.
- Any guard change. M006 owns the assertions.

## 6. Required production changes

### Core/domain

`crates/codegg-core/src/command_catalog.rs`: three fields on `CommandForm`; a `DEFAULT`
const so an existing literal gains one `..CommandForm::DEFAULT` clause instead of a
six-field rewrite; `check_catalog_bounds` extended to reject two forms sharing a path and a
form path that is a prefix of another form's path in the same command **unless** the
shorter one is declared as an intermediate node.

New `crates/codegg-core/src/command_tree.rs`:

- `Node { segment, command_id, form, summary, kind, capability, children }`.
- `top_level()` — one node per visible command, alphabetical, built once.
- `children_of(command_id, path)` — the next level, or empty.
- `resolve(input)` returning `Exact { command_id, form, argument }`,
  `Prefix { candidates, level }`, or `Unknown`.
- A `Resolution` that never consumes a token no declared form names, so `/agent foo` keeps
  `foo` as an argument rather than searching for a form called `foo`.

### Storage and migrations

None.

### Protocol and DTOs

None. `CommandExecute` already carries the form as a string.

### Runtime and concurrency

The trie is built once behind a `OnceLock` from `the_catalog()`; no mutation, no lock
contention on the read path.

### Frontend or operator surface

None in this milestone.

### Security and authorization

Per-form capability is the point: after a family merge, each sub-command carries its own
`CommandCapability`, so a merge cannot widen an authorization decision. `resolve` returns a
capability and the caller must not treat a parent's capability as the child's.

### Documentation and static guards

`architecture/command.md` records the path contract and that `form` is a path.

## 7. Ordered work packages

### Work package A — Schema

Add `summary: &'static str`, `capability: Option<CommandCapability>`, and
`capability: Option<CommandCapability>` to `CommandForm`; add `CommandForm::DEFAULT` with
`summary: ""`, `capability: None`. Document `form` as a space-delimited
path. Migrate every existing literal with the functional-update clause. Acceptance: the
crate compiles with no behaviour change and the catalog's existing tests pass untouched.

### Work package B — Tree

Implement `command_tree` over `the_catalog()`. Sorting is case-insensitive by segment with
a byte-order tiebreak so the order is deterministic. Acceptance: unit tests for shape,
ordering, depth, and an empty tree case.

### Work package C — Resolution

Implement `resolve`. Rules: the first token names the command (by name or alias); the
following tokens are matched against declared form paths, longest first; a token sequence
that no form declares is returned as `Prefix` with the candidates at that level; the
remainder is the argument. Acceptance: tests for exact, prefix, unknown-command, and
argument-carrying inputs, including one command whose argument looks like a sub-command.

### Work package D — Validation and bounds

Extend `check_catalog_bounds` for duplicate and prefix-colliding paths. Acceptance: a test
that a leaf declared as `preview` alongside `preview apply` is rejected.

## 8. Failure, cancellation, restart, and contention semantics

Not applicable: the tree is immutable and derived at first use. A `Unknown` resolution is a
returned value, never a panic.

## 9. Compatibility and migration

Additive schema; the catalog version moves once. No existing form's wire key changes, so no
effect-table arm moves and no persisted state is affected. No spelling is retired in this
milestone; retirement is M003 and M004, and it deletes rather than aliases.

## 10. Required tests

### Focused unit tests

- Trie shape and alphabetical order at each level.
- Resolution of bare, exact, prefix, and argument-bearing input.

### Integration tests

- Every form in `the_catalog()` resolves to itself through `resolve`.
- No two forms in one command share a path; no leaf is a prefix of a sibling.

### Restart and recovery tests

None.

### Contention and cancellation tests

None.

### Security and negative tests

- A family whose forms carry different capabilities resolves each form's own capability;
  the parent's is never substituted.
- An unknown form path resolves to `Unknown`, not to the command's default form.

### Migration and compatibility tests

- The catalog version moved by exactly one.

## 11. Required verification commands

```bash
cargo test -p codegg-core -- command_catalog
cargo test -p codegg-core -- command_tree
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_frontend_action_set.py
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/command.md`: `form` is a space-delimited path; the tree is a projection; the
form path is a path, and a retired name is not a compatibility surface.

## 13. Acceptance criteria

1. `command_tree` exposes the top level, a level query, and `resolve`.
2. Every catalog form resolves to itself.
3. A prefix collision is rejected by `check_catalog_bounds`.
4. `git diff --name-only` lists nothing under `crates/codegg-tui/`.
5. `scripts/verify.sh quick` is green.

## 14. Stop conditions

- A form path cannot be expressed without changing `CommandExecute`. Report; do not change
  the protocol inside an infrastructure milestone.
- The mechanical migration cannot be made readable. Report and propose a smaller schema
  change rather than a 200-literal rewrite reviewed blind.
- A resolved capability cannot be expressed per form. Report; do not widen a capability.

## 15. Closure evidence required

- Tree and resolver test output.
- The collision negative test.
- The ownership guard output.
- `scripts/verify.sh quick` output.
- A statement that the composer was not touched.

## 16. Handoff notes

Do not migrate any family here. The value of this milestone is that M002 can be written
against a resolver that already works, and that M003/M004 become catalog edits rather than
code. If a temptation arises to fix a command along the way, it belongs to the sibling
consolidation workstream.
