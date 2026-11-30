# Command Surface Consolidation Milestone 002 — Classification and Ownership

Status: ready for handoff — this plan is the **unstarted remainder** of M002, whose first
round landed as `486288542` (nine effect rows plus the exemption-ownership transfer). The
registry therefore calls M002 `active`, not `ready`: part of the milestone is in the tree and
this document is the bounded half that is not.
Repository baseline: `01cdd599f` (2026-11-28)

Source roadmap: `plans/subsystems/command-surface-consolidation-corrective-addendum.md` §7 M002

Long-term requirements:

- `plans/000-long-term-specification.md` — the command-catalog ownership clause.
- `plans/001-terminology-and-domain-model.md` — `### Command`.

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (accepted).
- `plans/adrs/ADR-0057-daemon-plugin-catalogue-ownership.md` (accepted).

Primary class: **capability**.

## 1. Objective

Finish M002: of the 26 forms in its scope, none is left with a declared kind that disagrees
with its execution path. Each becomes exactly one of — **served** with an effect-table row and
a `command.execute` route, **reclassified** to `FrontendEffect` with a declared action, or a
**named route gap** with a recorded owner (M007). No row is deleted and no protocol variant is
added.

## 2. Why this milestone is ready

Three things landed since M002 was drafted, and the milestone stalled twice for want of them:

- **The split is written down.** `docs/command-surface-exemptions.toml` now assigns each of
  the 68 entries to the milestone that will remove it (M002 23, M003 19, M004 16, M005 7,
  M007 3). Scope and owner count are different numbers: M002's scope is 26 forms, its owner
  count is 23, and the three-form difference is exactly the M007 gaps.
- **The classification rule has three arms, not two.** A daemon-side handler with an existing
  typed `CoreRequest` is served; a presentation-only handler is reclassified; a daemon-side
  handler with no typed request is a gap. The addendum §7 M002 "carrier check" records it.
- **The guard exists.** `scripts/check_command_catalog_ownership.py` compares the catalog, the
  effect table and the exemption manifest in both directions and self-tests 15 defect classes.

## 3. Current implementation evidence

- Catalog version 5; `crates/codegg-core/src/command_catalog.rs`.
- Census: 167 composer rows (160 Builtin, 5 Dialog, 2 Template), 159 catalog ids, 159 dispatch
  arms, 76 effect rows over 75 ids, **49** unserved `DaemonEffect` forms, 9 unexecutable rows,
  2 stubs, 7 out-of-guard rows.
- `/memory-consolidate` is served (`1/1`): Memory M002 added its effect row and
  `MemoryConsolidate` route, which is why the unserved total is 49 and not 50.
- The M002-owned 23 are: `/agent`, `/agents` (`--all`, `diff`, `reload`, `show`,
  `validate`), `/chat-send`, `/doctor`, `/habit-dismiss`, `/habits`, `/import`, `/loop`,
  `/new`, `/plan`, `/research`, `/research-open`, `/research-runs`, `/research-show`,
  `/sandbox`, `/search`, `/skill-promote`, `/skill-proposal`, `/skill-proposals`,
  `/start`, `/terminal`, `/tests`.

## 4. Invariants that must not regress

1. No new protocol variant and no new `CoreRequest` family: M007 owns those.
2. No row is deleted in this milestone; deletion belongs to M003/M004 by disposition.
3. A frontend-effect form's action must be declared in
   `crates/codegg-core/src/frontend_action.rs`, and every declared action carries a
   non-mutating disposition (`NonMutating`, or `ProcessLaunching`). A form whose handler
   mutates durable state can never be reclassified.
4. The catalog stays the only source of command identity; the TUI holds no path table.
5. The guard and the census agree: no row without a route, no route without a row.
6. An exemption that remains is named and owned; an exemption that is fixed is removed in the
   same change.

## 5. Scope

In: `crates/codegg-core/src/command_catalog.rs` (per-form `kind` and `capability`),
`crates/codegg-core/src/frontend_action.rs` (variants, `as_str`, declarations, form mapping),
`src/core/daemon_commands.rs` (effect rows, `build_inner_request` arms, the effect-table
test's expectation list), `crates/codegg-tui/src/command_route.rs` (dispatch of any new
action), `docs/command-surface-exemptions.toml`, and the addendum's M002 scope note.

Out: deletions (M003/M004), the dialog/template enumeration (M005), typed requests for the
route gaps (M007), and the popup's ordering or level behaviour (the hierarchy workstream).

## 6. Required production changes

**Frontend reclassifications (15).** `/agent`, `/agents`'s five forms, `/habits`, `/import`,
`/plan`, `/research-open`, `/research-runs`, `/research-show`, `/search`, `/tests`, and
`/terminal`. Each needs: `kind: FrontendEffect` on the form, one `FrontendAction` variant
with its `as_str` arm, one declaration with a non-mutating disposition, one
`action_for_form` entry, and a dispatch arm in `command_route.rs` that reaches the handler the
command already uses. `/terminal` tests this: `FrontendAction::FocusTerminal` already exists
and already names the panel, so the form maps to it rather than adding a variant.

**Daemon serves (8).** `/loop` → `ScheduleCreate`; `/new` → `SessionCreate` (the daemon
resolves the directory from its trusted workspace-root authority); `/sandbox` →
`SandboxProfileSet`; `/skill-promote`, `/skill-proposal`, `/skill-proposals` →
`SkillPromotion`; `/start` → `SessionPromptSubmit`. Each gains an effect-table row keyed
`(command_id, form)`, a `build_inner_request` arm built from `CommandContext` alone, a
capability on the form, and removal of its exemption.

**Route gaps (3, to M007).** `/doctor`, `/habit-dismiss`, `/research`: no `Doctor*`,
`Habit*` or `Research*` request exists. Keep `unserved_form`, owner `M007`, and never
reclassify them — their handlers do daemon work, and blessing that as a frontend effect is the
defect `FrontendEffect` exists to prevent.

**`/chat-send` (open).** `build_inner_request` returns **one** request and ensure-then-send
is two, so it cannot be served by a plain arm. Decide it on evidence, in this order: if the
daemon's route can obtain the channel id without a frontend-supplied identifier, serve it; if
not, it is a gap owned by M007 and its exemption says so. Do not record it as served until a
test proves the route builds and the response path is handled.

## 7. Ordered work packages

**WP1 — frontend declarations.** Accept: every one of the 15 has a declared non-mutating
action; `check_frontend_action_set.py` reports closed in both directions; the TUI dispatches
only declared actions.

**WP2 — daemon arms.** Accept: each of the 8 builds its request from `CommandContext` alone,
the effect-table test lists the new rows, and a call through `command.execute` produces the
expected `CoreRequest`.

**WP3 — gaps recorded.** Accept: three (or four, if `/chat-send` fails WP2) exemptions remain,
each owned by M007 with a reason naming the missing request.

**WP4 — exemptions reconciled.** Accept: `unserved_form` for M002-owned entries is zero apart
from the recorded gaps; the M003/M004/M005/M007 counts are unchanged from the transfer.

**WP5 — catalog version.** Accept: one version bump for the whole milestone (5 → 6), stated in
the report, not one per work package.

## 8. Failure, cancellation, restart, and contention semantics

The catalog is a single-writer resource: no other milestone may hold
`crates/codegg-core/src/command_catalog.rs` while this runs, and the TUI files here are off
limits to any concurrent composer change. A work package that cannot complete leaves its
exemptions in place — a half-applied classification that removed an exemption would be worse
than no change, so removal is the last step of each package.

## 9. Compatibility and migration

No command name changes and no row is deleted, so nothing a user types stops working. The only
observable change is that a form the catalog called a daemon effect either becomes one that
really is routed, or stops claiming to be. No legacy handling is required because no spelling
is retired here.

## 10. Required tests

- One test per served form: the route builds the expected request from a `CommandContext`.
- One test per reclassified form: `action_for_form` resolves and the action is declared
  non-mutating.
- The effect-table test updated to the new row set, and the catalog test updated for per-form
  `kind` and `capability`.
- The guard's own self-test must still reject all 15 injected defect classes.

## 11. Required verification commands

```bash
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_command_catalog_ownership.py --self-test
python3 scripts/check_frontend_action_set.py
python3 scripts/command_surface_census.py --json
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib daemon_commands
CARGO_BUILD_JOBS=2 cargo test -p codegg-core -- command_catalog
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui -- command_route
cargo fmt --all -- --check
scripts/verify.sh quick
```

`cargo fmt --all`, not `cargo fmt -p <crate>`: this change reaches the root package, the TUI
and codegg-core, and a per-package check has already let unformatted code through once.

## 12. Documentation updates

The addendum's M002 scope note gains the final table: form → disposition → request or action,
plus the resulting exemption counts. `architecture/command.md` gains one sentence stating that
a form's kind is a claim about its execution path and the effect table is the evidence.

## 13. Acceptance criteria

1. Every one of the 26 scope forms is served, reclassified, or a named M007 gap, with the
   disposition recorded per form.
2. `unserved_form` exemptions owned by M002 number exactly the recorded gaps, and no other
   milestone's count moved.
3. The census reports the same unserved total minus the forms this milestone served, and the
   guard is clean with its self-test passing.
4. No protocol variant was added and no row was deleted.
5. `scripts/verify.sh quick` green.

## 14. Stop conditions

- Stop if serving a form requires a `CoreRequest` variant that does not exist — record the gap
  and continue; do not add the variant.
- Stop if a reclassification needs a *mutating* frontend disposition — that is not a
  reclassification, it is a gap.
- Stop if a change would require `crates/codegg-core/src/command_catalog.rs` and another
  milestone's writer is active; wait, do not merge the work.
- Do not stop to ask about arithmetic. If two counts disagree, record both, name which one the
  manifest holds, and take the conservative arm.

## 15. Closure evidence required

The per-form disposition table; census before and after with both numbers; the exemption counts
by owner; the catalog version; the observed test counts for the three cargo targets; and the
guard's self-test output.

## 16. Handoff notes

The lesson from the two stalled attempts is in §14's last stop condition: this milestone's
question is never "what does the number mean" once §2 has stated it — it is "which arm does
this handler fit". Time spent on arithmetic disagreements is time not spent reading handlers,
and the handler is the only evidence that settles the classification.
