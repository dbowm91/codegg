# Command Surface Consolidation Milestone 001 — Census and Guard

Status: draft — not ready for handoff
Repository baseline: `77f32ebe` (2026-11-28)

Source roadmap: `plans/subsystems/command-surface-consolidation-corrective-addendum.md` §7 M001

Long-term requirements:

- `plans/000-long-term-specification.md` — the command-catalog ownership clause.
- `plans/001-terminology-and-domain-model.md` — `### Command`.

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (accepted).
- `plans/adrs/ADR-0057-daemon-plugin-catalogue-ownership.md` (accepted; the plugin kind
  split is correct and is not a finding).

Primary class: **invariant**.

## 1. Objective

Make the command surface measurable and enforced. One derived census, one guard that
fails on a duplicate identity row, a false kind declaration, an unexecutable row or a
stub, and one recorded exemption manifest that names every defect the later milestones
remove. This milestone changes **no user-visible command**: the catalog, the effect table,
the registry and the dispatch arms are untouched.

## 2. Why this milestone is ready

No hard dependency. The census at the baseline is already derived and stable, and the
existing guard (`scripts/check_command_catalog_ownership.py`) is clean and self-tests, so
this extends a working detector rather than introducing one. No ADR is needed: it adds no
authority and changes no ownership boundary.

## 3. Current implementation evidence

Derived at the baseline by joining four sources:

- the catalog — `crates/codegg-core/src/command_catalog.rs`, 159 `command_id` entries;
- the TUI registry — `CommandRegistry::built_in_commands` in
  `crates/codegg-tui/src/command.rs`, 167 rows (160 `Builtin`, 5 `Dialog`, 2 `Template`);
- the dispatch arm — `App::dispatch_builtin_command`, 159 arms;
- the daemon effect table — `src/core/daemon_commands.rs`, 75 rows over 74 ids, closed
  against the `dispatch_command_effect` match arms by an existing test.

Measured defects:

1. **50 `DaemonEffect` forms have no effect-table row.** (Corrected from 45 on 2026-11-28:
   the census found five `/agents` forms — `--all`, `show`, `diff`, `validate`, `reload` — that
   the original inventory omitted. They are real catalog entries and M002 owns them; see the
   addendum §4.2 measurement correction.) None is reached through
   `command_route::send_command`, so no command fails today; the declaration is false, and
   a frontend that routed them through `command.execute` would receive
   `command_not_served`. Two families reach the daemon by a second route:
   `interactive_terminal` issues raw `CoreRequest::InteractiveProcess*` requests, and
   `/plan` renders the plan the daemon already publishes in the session projection.
2. **9 `/lsp-*` rows cannot execute** in the shipped daemon configuration. Five read
   `app.lsp_tool`, which is `None` at both production construction sites; four answer with
   a hardcoded notice. Two of the five also answer the notice when a core client is
   present.
3. **2 stubs**: `/fork` prints that forking needs a CLI flag, and `/variants` prints
   `default (no suffix)` without reading the variant set.
4. **1 duplicate identity row**: `/stats` and `/tui-stats` are two rows for one action
   with two different descriptions; the catalog already treats `/tui-stats` as an alias.
5. **7 rows outside the guard**: the 5 `Dialog` and 2 `Template` rows are invisible to the
   guard because it parses only `CommandAction::Builtin`. That is an intentional exemption
   in the detector, not a failing check, and it is why the composer can carry rows the
   catalog has never heard of.

## 4. Invariants that must not regress

- The daemon catalog remains the single definition of what commands exist (ADR-0052).
- The effect table remains closed in both directions against the dispatch match arms.
- The TUI holds no command-kind table of its own.
- The catalog `version` does not move, because the catalog does not change in this
  milestone.
- `scripts/verify.sh quick` stays green at the end of the milestone.

## 5. Scope

### In scope

- A census generator that derives the row table from the four sources.
- Extension of `scripts/check_command_catalog_ownership.py` with the five checks in §7.
- A recorded exemption manifest listing every current defect with the milestone that
  removes it.
- Wiring the guard into `scripts/verify.sh quick` (it is already in CI).

### Explicitly out of scope

- Any edit to `command_catalog.rs`, `daemon_commands.rs`, `command.rs`, or any
  `commands/*.rs` handler.
- Any deletion, fold, reclassification or fix. Those are M002–M004.
- Any change to the popup, palette, panel or keymap.
- Adding a second guard. This milestone extends the existing one.

## 6. Required production changes

### Core/domain

None.

### Storage and migrations

None.

### Protocol and DTOs

None.

### Runtime and concurrency

None.

### Frontend or operator surface

None user-visible. The census is a developer artifact.

### Security and authorization

None. The guard does not change authority; it makes an existing undeclared state visible.

### Documentation and static guards

`scripts/check_command_catalog_ownership.py` gains the checks; a new manifest
`docs/command-surface-exemptions.toml` records them; `scripts/verify.sh` adds the guard to
`run_guards()` if it is not already there.

## 7. Ordered work packages

### Work package A — Census generator

Intent: one command reproduces the plan's tables.

- Parse the catalog, the registry's `built_in_commands`, the dispatch arms and the effect
  table. Emit a stable, sorted table of `(name, action, catalog_id, declared_kind,
  forms, served, arm, description)`.
- Reuse the scanner helpers the guard already has rather than writing a second parser. If
  the existing regex parsing proves too brittle (interpolated strings, multi-line
  descriptions), **stop** and propose a generated-artifact approach modelled on
  `scripts/generate_builtin_agents.py` — a build-time emitter the guard reads — rather than
  a second hand-maintained list.
- Acceptance: the emitted counts equal 167 rows, 160/5/2 by action kind, 159 catalog ids,
  159 arms, 75 effect rows, 50 unserved daemon forms, 9 unexecutable rows, 2 stubs.

### Work package B — Guard checks

Intent: each measured defect becomes a check, and each check proves it can fail.

- **B1 served-kind:** for every catalog `CommandForm` whose kind is `DaemonEffect`, the
  effect table must contain `(command_id, form)`, unless the id is named in the exemption
  manifest.
- **B2 execution path:** a `DaemonEffect` form must be reached by at least one
  `command_route::send_command` call or have an entry naming its route; a form reached only
  by a raw `CoreRequest` family must say so.
- **B3 duplicate identity:** no two `Builtin` rows may share one action while carrying
  different descriptions.
- **B4 stub:** no handler may contain an acknowledged stub string unless the command is in
  the stub exemption list.
- **B5 complete row set:** every composer row, including `Dialog` and `Template`, appears
  in the census; the seven non-`Builtin` rows are enumerated in the manifest as an
  explicit exemption rather than skipped.
- `--self-test` injects one synthetic defect per check and asserts the detector rejects
  each.

### Work package C — Exemption manifest

Intent: make every current defect a named, counted, owned entry.

- `docs/command-surface-exemptions.toml` with one entry per unserved form (50), per
  unexecutable row (9), per stub (2), for the duplicate row (1), and for the seven
  out-of-guard rows.
- Each entry carries `id`, `form`, `defect`, `owner_milestone`, and a one-line `reason`.
- The guard fails if an entry names a milestone that does not exist in the roadmap, or if
  a defect exists that no entry covers.

### Work package D — Wiring and non-vacuity

Intent: the guard actually runs, and its green means something.

- Add the guard to `run_guards()` in `scripts/verify.sh` if absent.
- Prove non-vacuity three ways: `--self-test` green; removing one manifest entry turns the
  guard red on the real tree; re-adding it turns it green.

## 8. Failure, cancellation, restart, and contention semantics

Not applicable — no runtime path changes. The guard is a static check with no state.

## 9. Compatibility and migration

No compatibility effect: nothing in the catalog, the protocol or the storage changes. The
manifest is additive and is deleted as later milestones empty it.

## 10. Required tests

### Focused unit tests

- The census generator's counts and its stable ordering on the real tree.

### Integration tests

- The existing catalog/registry set-equality test still passes.
- The existing `the_effect_table_is_closed` test still passes.

### Restart and recovery tests

None.

### Contention and cancellation tests

None.

### Security and negative tests

- `--self-test` for each of B1–B5, each proven to fail on its own injection.
- One real-tree negative: an injected duplicate row and an injected stub string are both
  rejected.

### Migration and compatibility tests

None.

## 11. Required verification commands

```bash
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_command_catalog_ownership.py --self-test
cargo test -p codegg-core -- command_catalog
cargo test --test core_daemon -- command_catalog
scripts/verify.sh quick
```

`quick` is the gate; the guarded checks must be in it, because CI is a strict subset of
`quick`.

## 12. Documentation updates

- `architecture/command.md` records that the catalog, the registry, the arms and the effect
  table are joined by a guard, and names the exemption manifest.
- `docs/command-surface-exemptions.toml` is the manifest itself.
- No change to `docs/tui.md`, because no surface changes.

## 13. Acceptance criteria

1. One command prints the census, and its output matches the roadmap's tables.
2. The guard fails on each of the five defects when injected, and passes on the real tree
   through the manifest.
3. The manifest enumerates 50 unserved forms, 9 unexecutable rows, 2 stubs, 1 duplicate
   row and 7 out-of-guard rows, each with an owning milestone.
4. `git diff --name-only` touches no file under `crates/codegg-core/src/`,
   `crates/codegg-tui/src/`, or `src/`.
5. `scripts/verify.sh quick` is green.

## 14. Stop conditions

- The census cannot be derived reliably from source without a generated artifact. Report
  and propose the generator rather than hand-listing the surface.
- A check cannot be made non-vacuous. Report it; do not ship a check that cannot fail.
- An exemption entry has no owning milestone. Report rather than inventing one.
- A defect is found that the roadmap's six clusters do not cover. Record it in the manifest
  with no owner and report, rather than widening M001.

## 15. Closure evidence required

- The census output at the baseline.
- Guard output on the real tree, and `--self-test` output.
- The manifest with counts and owners.
- The non-vacuity proof: one removed entry turns it red.
- `scripts/verify.sh quick` output.
- A statement of what was **not** verified: whether each of the 50 local handlers performs
  what its description says. That is M002's measurement, not this milestone's.

## 16. Handoff notes

The guard is the only deliverable with lasting value; the census is its input. Keep the
guard in the existing file so there is one detector, not two. Do not fix any command in
this milestone even where the fix looks trivial: the catalogue edit is what M002–M004 are
for, and a mixed diff makes the exemption manifest meaningless.
