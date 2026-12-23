# Command Surface Projects and Worktree Corrective Milestone 001 — The Composer's Enter Contract

Status: ready

Repository baseline: `524bccff8` (`feat/auto-20261128-eff72923`; the only untracked paths at plan time are this line's own planning documents)

Source roadmap:

- `plans/subsystems/command-surface-projects-and-worktree-corrective-addendum.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md`

Primary class: invariant

## 1. Objective

A typed command name that exactly matches a catalog identity runs that identity, whatever other identity shares its prefix, and a form entered without its required argument leaves a composer with no popup left over it.

This milestone changes no catalog identity, description, form or version. It repairs the one resolver path both M002 and M004 depend on: a renamed tree and a live worktree list are both unreachable while an exact name that prefixes another name cannot be run.

## 2. Why this milestone is ready

Depends on nothing. The defect is inside one function in `crates/codegg-tui/src/app/mod.rs`, the resolver beneath it (`codegg_core::command_tree::resolve`) already returns an exact resolution for these spellings, and the affected name set is derivable from the catalog's own name set rather than needing discovery.

## 3. Current implementation evidence

`App::handle_slash_enter` (`crates/codegg-tui/src/app/mod.rs:9544`) is, in order:

1. `let level = self.slash_level(); if level.unresolved { return; }`
2. `let candidates = self.slash_candidate_nodes();`
3. `if !level.filter.is_empty() && candidates.len() > 1 { return; }` — **the defect**
4. select `candidates.get(self.prompt_state.completion_sel)`
5. a node that groups children and declares no form of its own narrows (`complete_slash_candidate(node, true)`)
6. otherwise complete, then `finish_slash_resolution`

Step 3 returns before either completing or resolving, and it leaves `prompt_state.show_completions` untouched, so the popup stays open and a second Enter takes the same branch. Every spelling that is a proper prefix of another catalog name is therefore un-runnable from the composer while the tree is filtered.

That arm arrived with `86db334c3` (2026-11-28, `feat(tui): complete the command tree instead of a flat list of names`). Its parent's `accept_completion` had no `Slash` branch: Enter completed the text and closed the popup, and a second Enter ran the command.

Blast radius is provable from the name set alone — a spelling is blocked iff at least two canonical names start with it: `/agent`, `/connect`, `/models`, `/stop`, `/task`, `/test`. Three were driven live in an isolated `HOME` / `CODEGG_DATA_HOME` / `CODEGG_DAEMON_HOME` at 150x45: `/models` and `/agent` and `/connect` are each dead, while `/models ` (trailing space) opens `┌ Models ─`, `/agents` opens `┌ Agents ─` and `/connections` opens.

A second defect sits in the same path. `App::finish_slash_resolution` handles `argument_required && argument.trim().is_empty()` by calling `add_assistant_text(format!("accepted args: {argument_hint}"))` and returning **before** `show_completions` is cleared, so a bare argument-required form prints its hint underneath a popup that never closes.

## 4. Invariants that must not regress

- An exact name always runs, and runs the identity it names.
- A partial filter still narrows and never runs an identity the filter does not name.
- A grouping level that declares no form of its own still narrows on Enter rather than running.
- No catalog identity, description, form, effect key or catalog version moves in this milestone; `check_command_catalog_ownership.py` must be green without a manifest edit.

## 5. Scope

### In scope

An exact-match arm in `handle_slash_enter` that selects the exactly-named candidate and falls through to the existing group-versus-form decision, so a form-bearing name runs and a grouping name still narrows; the arm is consulted only when the filter is non-empty and an exact canonical-name or alias match exists.

Clearing completions in `finish_slash_resolution`'s argument-hint arm.

### Explicitly out of scope

Adding, renaming, folding or retiring any command (M002 and M003 own those); the popup's rendering, ordering or width; the longest-common-prefix completion behaviour; dialog and palette key handling; any desktop change.

## 6. Required production changes

### Frontend or operator surface

`crates/codegg-tui/src/app/mod.rs`: the exact-match arm in `handle_slash_enter`, and the completion clear in `finish_slash_resolution`.

### Core/domain

No change. `codegg_core::command_tree::resolve` and `top_level()` already answer these spellings.

### Protocol, DTOs, storage and migrations

None.

### Runtime and concurrency

None. The path is synchronous and holds no daemon waiter.

### Security and authorization

None, but note the direction of the change: it makes dispatching reachable that was already declared and already authorized. It grants nothing new — each identity's own capability gate is where it was.

### Documentation and static guards

`scripts/check_command_catalog_ownership.py` stays green with no manifest change, which is itself the proof that no identity moved.

## 7. Ordered work packages

### Work package A — the exact-match arm

Consult an exact canonical-name or alias match ahead of the multi-candidate guard, select it, and let the existing `declares_form()` branch decide narrow-versus-run. Acceptance: all six spellings dispatch; `/mod` still narrows; a filter matching two names with no exact match behaves as today (no dispatch, no stuck state); an exact grouping name still narrows.

### Work package B — the hint path

Clear `show_completions` when the argument hint is printed. Acceptance: a bare argument-required form leaves the composer with no popup.

### Work package C — the live receipt

Drive the six spellings in an isolated environment at 150x45 and record the text evidence per spelling, the shape the 2026-12-01 audit used.

## 8. Failure, cancellation, restart, and contention semantics

Unchanged. The resolver is synchronous; there is no daemon work, no idempotency key and no restart state on this path.

## 9. Compatibility and migration

No wire, storage or catalog break. Catalog version is unchanged, so no pinned frontend is refused. An older frontend keeps the old resolver behaviour, which is its own binary's defect and not a protocol question.

## 10. Required tests

- One case per blocked spelling asserting the **dispatched identity**, not merely that the popup closed: `/agent`, `/connect`, `/models`, `/stop`, `/task`, `/test`.
- A partial filter (`/mod`) that narrows and dispatches nothing.
- An exact grouping-level name that still narrows.
- A filter with two candidates and no exact match that dispatches nothing.
- The argument-hint path leaving `show_completions == false`.
- The existing route-resolution cases in `crates/codegg-tui/src/command_route_tests.rs` stay green unchanged.

New bodies must satisfy `check_test_assertion_quality.py` and `check_test_duplication.py`; a body that asserts only that a popup closed does not meet this plan.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib -- command_route
cargo test -p codegg-tui --lib
python3 scripts/check_command_catalog_ownership.py
cargo fmt && git diff --check
scripts/verify.sh scoped
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/tui.md` (the completion section, if it describes Enter's behaviour) and `docs/tui.md`'s key table, in the same change. `CHANGELOG.md` gains one line: an exact command name now runs even when a second command shares its prefix.

## 13. Acceptance criteria

All six spellings run from the composer and dispatch their own identity; `/mod` still narrows; a grouping name still narrows; the argument-hint path leaves no popup; the catalog is untouched at the same version; every guard green; a live receipt per spelling.

## 14. Stop conditions

Stop and report rather than improvise when:

- the fix cannot be made without changing `command_tree::resolve`'s contract or `top_level()`'s shape;
- a spelling is blocked by some *other* mechanism after this arm is added (the arm is then not the whole defect, and the remainder needs its own finding);
- an exact name is also an alias of a different identity, which would make exact-match selection ambiguous — record it and re-plan the precedence rule rather than picking one silently.

## 15. Closure evidence required

- The per-spelling unit tests plus the live `tui-test` receipt, with exact commands recorded.
- `verify.sh quick` exit status.
- Closure record at `plans/closure/command-surface-projects-and-worktree-corrective/001-status.md` with a requirement-to-evidence matrix.

## 16. Handoff notes

- Baseline `524bccff8`; re-check it at handoff rather than trusting this line.
- M004 depends on this milestone: a worktree-name list is only reachable once an exact name runs.
- No code was changed while writing this plan.
