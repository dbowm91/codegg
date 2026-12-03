# Command Surface Projects and Worktree Corrective Milestone 005 — /worktree new [name]

Status: blocked — hard dependency M004

Repository baseline: `524bccff8` (`feat/auto-20261128-eff72923`; the only untracked paths at plan time are this line's own planning documents)

Source roadmap:

- `plans/subsystems/command-surface-projects-and-worktree-corrective-addendum.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`

Applicable ADRs:

- `plans/adrs/ADR-0077-command-form-argument-sources.md` — accepted prerequisite for M004; this milestone consumes the same declaration shape.
- `plans/adrs/ADR-0033-directory-tied-project-identity-and-client-working-directory.md`

Primary class: capability

Owner decision this plan implements: **`/worktree new` creates and switches to a new worktree with a generated name; `/worktree new <name>` names it as the user typed** (2026-12-01).

## 1. Objective

`/worktree new` creates a worktree of the current project with a generated name and switches to it. `/worktree new <name>` does the same with the given name. The new subcommand appears in the `/worktree ` listing as its first row, which is the listing M004 already generates.

## 2. Why this milestone is blocked, and on what

**M004**, and only M004. This milestone cannot be planned against a picker that does not exist: it adds a row to a listing M004 generates, reuses M004's switch path as its second half, and rides M004's argument-source declaration so that `/worktree new` and `/worktree <name>` share one completion surface. Starting it earlier would build a second way to reach a worktree.

ADR-0077 is not this milestone's blocker, because `new` is a static form: it needs no runtime value, only an optional argument. It is listed above because its acceptance is what makes the family coherent.

## 3. Current implementation evidence

- `/worktree` is a single bare `FrontendEffect` form today; M004 adds the worktree-name form and the picker.
- The daemon already expresses the operation: `SessionLaunchPlacementDto::NewManagedCheckout { base_ref, target_branch }` on `CoreRequest::SessionLaunch`.
- `Capability::WorktreeCreate` (`worktree_create`) is already declared in the daemon, so the operation has an authorization identity and needs no new one.
- There is no `new` subcommand and no generated-name rule in the frontend today.

## 4. Invariants that must not regress

- **One creation path.** `/worktree new` and the picker's create action are the same code path; a second path is the defect.
- **The daemon is authoritative for the name and the collision.** A name the frontend generates is a proposal; the daemon refuses a collision and the refusal is surfaced, not retried silently until something is free.
- **One name generator.** Decision D5: reuse the daemon's deterministic managed-checkout branch minting rather than writing a second generator in the frontend. Two generators mint two different names for one worktree.
- **Creation is authorized where it already is**: `Capability::WorktreeCreate`. Adding the subcommand grants nothing new.
- **A generated name is never `new`**, or the subcommand shadows a worktree — the same stop condition M004 records.
- **Create then switch is one gesture and two requests.** A create that succeeds and a switch that fails must leave a worktree that exists and a typed message saying so; it must not report the whole thing as failed, hiding a created worktree.

## 5. Scope

### In scope

The `new` form on the `/worktree` descriptor; its optional trailing argument; the generated-name rule; the create request; the switch that follows it; collision and refusal handling; the row's appearance in the M004 listing.

### Explicitly out of scope

Choosing a base branch interactively; naming a worktree from a branch the user picks; deleting (M006); remote placement; a second generator; a new `CoreRequest`.

## 6. Required production changes

### Core/domain

`CommandForm` for `new`: `form: "new"`, `kind: CommandKind::FrontendEffect`, `argument_hint: "<name>"`, `argument_required: false`, `argument_source: None`. The `/worktree` description names creation as well as switching. Catalog version bumps by one and its pinning test is updated with the previous value recorded in place.

### The generated name (decision D5)

`NewManagedCheckout` requires a `target_branch`, so a name must reach the daemon. The recommended implementation is that the frontend derives the name with **the daemon's own documented rule** and passes it, leaving the daemon's uniqueness check authoritative. Two outcomes must be distinguished: a generated name the daemon refuses as taken is retried with the rule's next candidate a bounded number of times, and a refusal for any other reason is surfaced unchanged.

### The base ref (decision, recorded because the owner has not taken it)

Recommended: the current session's base ref when the binding carries one, otherwise the project's default branch. The plan states this so the choice is visible rather than implied; a different answer changes the created branch's ancestry and is the owner's to make.

### Frontend or operator surface

`/worktree new` and `new <name>` dispatch from the composer; the picker's create action calls the same function. On success the milestone performs M004's switch to the new `worktree_id`.

### Protocol, DTOs, storage and migrations

None. If the work below appears to need a protocol field, that is a stop condition, not a step.

### Runtime and concurrency

Create and switch are two requests; the turn is not blocked on them. A second create submitted while one is in flight is refused as already in flight rather than minting two worktrees.

### Security and authorization

`Capability::WorktreeCreate` gates the create, unchanged. The generated name is not a capability and does not widen anything; a caller without the capability is refused before a name is minted.

### Documentation and static guards

`check_command_catalog_ownership.py` and `check_frontend_action_set.py` stay green. Docs move with the behaviour.

## 7. Ordered work packages

### Work package A — the form

Acceptance: `/worktree new` resolves to the `new` form with no argument, `/worktree new foo` to the same form with `foo`, and the row appears first in the `/worktree ` listing.

### Work package B — the generated name

Acceptance: `/worktree new` produces a name by the daemon's rule, the daemon accepts it, and a taken name is retried a bounded number of times and then refused with a typed message.

### Work package C — create and switch

Acceptance: one gesture creates and lands on the new worktree; a switch failure after a successful create reports the created worktree rather than the whole gesture as failed.

### Work package D — the explicit name

Acceptance: `/worktree new <name>` creates with exactly that name; an invalid name is a typed refusal naming the rule.

### Work package E — the live receipt

Acceptance: an isolated environment at 150x45 shows `/worktree new` creating and switching with a generated name, and `/worktree new <name>` doing the same with the given one.

## 8. Failure, cancellation, restart, and contention semantics

A refusal leaves no worktree and says why. A created worktree whose switch was refused stays listed and is reachable from the picker, so a partial gesture is recoverable without a second create. Nothing is written that a restart must interpret.

## 9. Compatibility and migration

Catalog version bumps by one. No wire change: `NewManagedCheckout` is unchanged, which is the constraint that makes D5 a naming decision rather than a protocol decision.

## 10. Required tests

- Catalog: the `new` form exists, requires no argument, declares no source, and its hint is the name placeholder.
- Dispatch: `new` and `new <name>` reach the create path; a second in-flight create is refused.
- Generated name: two consecutive creates do not mint the same name; a taken name is retried then refused.
- Partial gesture: create succeeds and switch fails, and the message reports the created worktree.
- Listing: the `new` row appears once, first, above the worktree rows.

## 11. Required verification commands

```bash
cargo test -p codegg-core -- command_catalog command_tree
cargo test -p codegg-tui --lib -- command_route
cargo test -p codegg-tui --test tui_render -- worktree
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_frontend_action_set.py
cargo fmt && git diff --check
scripts/verify.sh scoped
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/command.md`, `architecture/tui.md`, `docs/tui.md`, the help overlay and `CHANGELOG.md`, in the same change as the behaviour.

## 13. Acceptance criteria

`/worktree new` creates and switches with a generated name; `/worktree new <name>` uses the given name; `new` is the first row of the `/worktree ` listing; one creation path serves the composer and the picker; collisions and invalid names are typed refusals; the catalog version is bumped; the live receipt exists.

## 14. Stop conditions

Stop and report rather than improvise when:

- **the daemon's minting rule cannot be reproduced in the frontend without a second implementation of it.** Then the honest options are a daemon-side mint request or an empty-`target_branch` convention, and both are protocol decisions this plan does not own. Do not write a second generator.
- `NewManagedCheckout` needs a new field to express what the user asked for.
- the base-ref decision in §6 changes what ancestry a created worktree has in a way the owner has not approved.
- the daemon permits a worktree named `new`.

## 15. Closure evidence required

- The catalog, dispatch, generated-name and partial-gesture tests; the live receipt; the base-ref decision as taken.
- Closure record at `plans/closure/command-surface-projects-and-worktree-corrective/005-status.md`.

## 16. Handoff notes

- Baseline `524bccff8`; re-check at handoff. M004 must be closed first.
- M006 depends on M004, not on this milestone; the two may proceed in either order after M004.
- No code was changed while writing this plan.
