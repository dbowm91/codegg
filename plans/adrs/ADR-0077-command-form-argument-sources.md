# ADR-0077 — Command Forms Declare Argument Sources, and Frontends Supply the Values

Status: **accepted** — 2026-12-01, on the decision owner's instruction to implement
M001–M006 of `command-surface-projects-and-worktree-corrective` in full. The
instruction is the owner's acceptance; it is recorded here with that attribution and
was not self-accepted by this document's author.

Two amendments were made at acceptance, both recorded below rather than folded
silently into the text above: the guard's rule became "the form must *accept* an
argument", and the resolver gained an arm so a declared source keeps working once
its form has children of its own.
Date: 2026-12-01
Decision owners: repository owner (David Bowman)

Related specification sections:

- `plans/000-long-term-specification.md` §9 (project, repository, workspace and worktree model)
- `plans/000-long-term-specification.md` §25 (TUI target behavior)
- `plans/001-terminology-and-domain-model.md` §5 (project and source-control terms)

Affected subsystem roadmaps:

- `plans/subsystems/command-surface-projects-and-worktree-corrective-addendum.md` (§5 target architecture, §10 decision D2, §7 M004)

Related ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` — accepted. The daemon owns the catalog and every frontend reads the same one; this ADR adds a field to that shared catalog and therefore must not create a second source of truth for what values exist.
- `plans/adrs/ADR-0033-directory-tied-project-identity-and-client-working-directory.md` — accepted. The project a command acts on is resolved by the daemon from the session's binding, not by the frontend walking its own path.

## Context

`/worktree` must become a worktree manager for the current project. Two of its three requested shapes need a value that does not exist until runtime:

- `/worktree ` lists `new` beside **one row per worktree of the current project**, so a name is one selection away.
- `/worktree <name>` switches to that worktree.

The catalog is a compile-time table of static descriptors (`CommandDescriptor` and `CommandForm` in `crates/codegg-core/src/command_catalog.rs`). It holds `name`, `form`, `kind`, `argument_hint`, `argument_required`, `summary` and `capability` — all `&'static str` or `Copy` values. It holds no data, and by ADR-0052 it is the single statement of what commands exist, read by the TUI, the desktop and the SDK.

So the form can say *a worktree name goes here* today (an `argument_hint` and `argument_required: true`), but it cannot say *these are the worktree names right now*. The values belong to the daemon's durable worktree store and change between keystrokes.

The requested user interface is also not a text field: the user expects the rows to be there when the space is typed, and expects to select one.

## Decision

**A command form declares an argument source; the frontend supplies the values at render time.**

`CommandForm` gains one additively-defaulted field:

```rust
pub argument_source: Option<ArgumentSource>,
```

with `ArgumentSource` a fieldless enum whose first — and, in this ADR, only — variant is `WorktreeNames`. `CommandForm::DEFAULT` carries `None`, so every existing entry is unchanged and no catalog entry has to be edited to stay correct.

The contract each side owes:

1. **The catalog declares the source.** It names *what kind of value* the form takes. It never carries the values, never carries a count, and never changes shape at runtime.
2. **A frontend that implements the source** resolves the values from the daemon, renders one selectable row per value beneath the form, and dispatches the form with the selected value as its argument.
3. **A frontend that does not implement the source** renders the form as it renders any argument-required form today: the hint and a text field. It degrades to typing, and the daemon remains the authority for whether the typed value exists.
4. **The daemon decides validity, always.** A supplied value that does not resolve is a typed refusal owned by the request handler. A frontend's row list is a convenience over the daemon's store, never an authorization or an existence proof.
5. **No identity moves.** The source is metadata on a form whose `command_id`, `form` path and `kind` are unchanged.

## Options considered

### Option A — a declared argument source (chosen)

The catalog stays static and complete, and a frontend that knows how to list live values lists them. The desktop and the SDK inherit a truthful description of the form without inheriting an implementation, because rule 3 defines what they do.

### Option B — a visible `select` subcommand, rejected

`/worktree select <name>` would need no schema change. It was rejected because the owner's requested interaction does not show it: `/worktree ` is supposed to put the worktrees in front of the user, and a `select` verb asks the user to name a mechanism instead of choosing an item. It also makes the empty space a level whose only child is a verb, which is a worse completion surface than the rows themselves.

### Option C — the daemon publishes dynamic catalog rows, rejected

The catalog would gain entries at runtime. This breaks ADR-0052 in two ways: the catalog would no longer be the same set in every frontend (a desktop opened before a worktree was created would hold a different catalog), and catalog *version* would become coupled to durable data rather than to a build, destroying its use as the mechanism that refuses a pinned frontend. A mutable catalog is a second source of truth for what commands exist.

### Option D — the frontend hardcodes the family and fetches rows itself, rejected

A frontend that knows `/worktree` takes worktree names has a private command catalog beside the shared one — the exact defect ADR-0052 and `check_command_catalog_ownership.py` exist to prevent. The declaration has to live in the catalog.

## Consequences

### Schema and guard

One field on `CommandForm`, defaulted to `None`. `check_command_catalog_ownership.py` must be taught that the field exists and must fail a declared source on a form that accepts no argument. The guard's parse of the catalog is arm-based and fails on an unrecognized arm, so the new field must be handled explicitly rather than skipped.

**Amendment at acceptance — the rule is "accepts", not "requires".** As proposed,
this section required `argument_required: true`. That is wrong for the interaction
the source exists to serve, for two independent reasons:

1. A required argument spends the bare spelling. `finish_slash_resolution` prints
   `accepted args: <hint>` and dispatches nothing when a required argument is empty,
   so `/worktree` alone would print a hint and never open the picker — the exact
   opposite of the requested behaviour.
2. A name form cannot be a second declared form. A `CommandForm`'s `form` is a
   literal path (`insert_form_path` tokenises it into fixed segments), and a worktree
   name is not a known literal; two bare forms are ambiguous, because `build_tree`
   takes the *first* entry whose path is empty. So there is one form, and the only
   thing that can distinguish "opens the picker" from "takes a name" is whether the
   argument is required.

The guard therefore requires a non-empty `argument_hint` — the form *accepts* an
argument — and its self-test injects a source on a hint-less form and requires the
injection to be rejected.

### Resolver

`command_tree::resolve_in` has one arm that answers `Exact` for a trailing token
that matched no child: a form whose `children` are empty, or which requires an
argument. Neither covers a declared source with children, so the arm gained
`|| current.argument_source.is_some()`.

**This amendment is not optional for any later source.** The arm was correct while
`/worktree` had no child. The moment the form gains its first subcommand (`new`),
`/worktree <name>` stops matching the children-are-empty arm, finds no child named `<name>`,
and answers `Unknown` — every worktree name unreachable, with no test failing unless
one is written for it. A fixture test in `command_tree.rs` now builds a form with both
a declared source and a declared child and asserts that a name still resolves, so the
next milestone cannot land that regression quietly.

A genuine *prefix* of a child stays a `Prefix`: the resolver cannot know whether
`/worktree n` means the child `new` or a worktree called `n`, and it must not guess.
The frontend's exact-name rule is what keeps the name selectable.

### Frontends

The TUI implements `WorktreeNames` in M004. The desktop and the SDK implement nothing and fall to rule 3 — which is a supported state, not a defect, and M004's closure record must say so rather than claiming desktop parity.

### Bounds

A row list is a rendering of a bounded daemon response. The existing `ManagedWorktreeList` response bound is the list's bound; the frontend adds no second list, no cache and no durable state. An empty list is a rendered empty state, not an error.

### What this does not decide

It does not decide switching semantics (whether a switch relaunches a session or retargets one — `command-surface-projects-and-worktree-corrective` D1), it does not decide creation or deletion behaviour (D4, D5), and it does not add a second argument source. A later source is a new variant and its own decision.

## Rejected alternatives, restated as rules

- The catalog never holds runtime data.
- The catalog never changes at runtime.
- A declared source never authorizes anything; the daemon's handler stays the authority.
- A frontend that cannot list a source is conformant as long as it renders the form as argument-required.

## Open question for acceptance

**Answered at acceptance: no.** The owner's instruction did not widen M004 to a second frontend, so rule 3 stands and the desktop is conformant without implementing `WorktreeNames`. The wire's `CommandFormDto` does not carry the field: that DTO already projects a subset of the catalog's form (it carries neither `summary` nor the form's `capability`), so omitting a third field is the existing shape rather than a new omission. The desktop therefore renders the hint and the daemon stays the authority for the value — which is rule 3's degrade path and rule 4's ownership, unchanged.
