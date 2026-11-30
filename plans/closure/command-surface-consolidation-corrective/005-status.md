# Command Surface Consolidation M005 — Closure Status

Status: **conditionally closed**. Production is complete, locally verified, and committed;
the missing evidence is hosted CI, which has never run for this worktree. That single
condition is named in §9. The milestone's own dependency line also names M004, which has
not landed; §10 records why that line does not gate this milestone's content.

Source implementation plan:
`plans/implementation/command-surface-consolidation-corrective/005-catalog-exemptions.md`

Source roadmap: `plans/subsystems/command-surface-consolidation-corrective-addendum.md` §7 M005.

Repository baseline reviewed: `97d79487c`, the M003 closure commit. Implementation commit:
`6414a63e3`. This record and the registry update follow it.

## 1. Executive finding

The milestone asked that no composer row exist outside the catalog. It delivered that, and
the mechanism matters more than the six rows: the defect was not six missing descriptors, it
was a guard that could not see four of the five `CommandAction` arms and silently skipped what
it could not parse.

- **Six** rows entered the catalog as `FrontendEffect` identities: four dialogs (`/models`,
  `/mcps`, `/files`, `/keybinds`) and two templates (`/pr`, `/issue`). `/review` is not a
  seventh — M003 folded it into the existing `review` id as its `files` form, which is this
  plan's stop condition S1 firing exactly as written.
- The guard's row source widened from `parse only built-in rows` to all five arms, and an
  unrecognized arm is now a hard finding rather than a skip.
- Rule 1 is restated from "every `BuiltinSlashAction` variant has exactly one catalog identity"
  to "every composer row's **name** resolves to exactly one catalog identity", because a
  dialog row has no `BuiltinSlashAction` to key on and `snake_case(Dialog::Model)` is not an
  id. The reverse direction (every catalog identity has at least one row) is unchanged.
- The `out_of_guard` defect class is **deleted**, not emptied. With every arm parsed, an
  exemption for one would be a blessed second list of what commands exist — the arrangement
  ADR-0052 replaced.

## 2. Census before and after

Every figure is `python3 scripts/command_surface_census.py --json` at the two commits; none is
typed from memory. "Before" is M003's closing measurement.

| Measure | Before (`97d79487c`) | After (`6414a63e3`) |
|---|---|---|
| Catalog identities | 131 | **137** |
| Catalog forms | 157 | **163** |
| ... `DaemonEffect` forms | 100 | **100** |
| ... `FrontendEffect` forms | 57 | **63** |
| TUI composer rows | 137 | **137** |
| `BuiltinSlashAction` variants | 131 | **131** |
| Dialog-arm rows | 4 | **4** |
| Template-arm rows | 2 | **2** |
| Rows outside the catalog guard | 6 | **0** |
| Declared-daemon forms with no effect row | 19 | **19** |
| Duplicate identities | 0 | **0** |
| Unexecutable rows | 0 | **0** |
| Acknowledged stubs | 2 | **2** |
| Manifest entries | 27 | **21** |
| Catalog version | 8 | **9** |

The composer-row count does not move: M005 changed **ownership**, not the surface. Six rows
that were already on screen acquired catalog identities. That is why the acceptance criterion
is `out_of_guard: 0` rather than a row count.

## 3. The six rows and their actions

| Row | Arm | Catalog id | `FrontendAction` | Disposition | Serves |
|---|---|---|---|---|---|
| `/models` (alias `/model`) | `Dialog(Model)` | `models` | `OpenModelsDialog` | `NonMutating` | form `("models","")` |
| `/mcps` | `Dialog(Mcp)` | `mcps` | `OpenMcpDialog` | `NonMutating` | form `("mcps","")` |
| `/files` | `Dialog(Files)` | `files` | `OpenFilesPanel` | `NonMutating` | form `("files","")` |
| `/keybinds` | `Dialog(Keybind)` | `keybinds` | `OpenKeybindDialog` | `NonMutating` | form `("keybinds","")` |
| `/pr` | `Template` | `pr` | `InsertCommandTemplate` | `NonMutating` | form `("pr","")` |
| `/issue` (aliases `/bugs`, `/features`) | `Template` | `issue` | `InsertCommandTemplate` | `NonMutating` | form `("issue","")` |

Four dialog rows take four actions rather than one parameterized action: the action is the
declared identity, and `check_frontend_action_set.py` requires each declared action to serve at
least one form, so collapsing them would make one action claim four dialogs and blur what a
frontend is permitted to dispatch. The two template rows **do** share one action, because the
template text lives in the registry row and copying it into the action layer would create a
second source of truth for it; the action is invoked with the row's own rendered text.

## 4. The behaviour delta, and why it is not a regression

`/pr` and `/issue` rendered their registry template and then **submitted** it as a turn. They
now render it into the composer draft and do not submit. This is recorded here rather than
left in the source diff, because the plan's §3 table describes the baseline as "inserts the
PR template into the composer" — which understates it — and the plan's §8 says "no runtime
path changes". Both statements are wrong about the baseline; the delta is nonetheless
required rather than optional:

- `CommandKind::FrontendEffect` is defined as a form the daemon is never asked to run, and the
  frontend-action disposition vocabulary admits only `NonMutating` ("changes only what the
  frontend is showing") and `ProcessLaunching`. Starting a turn is neither, so an action that
  submits could not be declared truthfully.
- The old behaviour was therefore the thing that could not survive catalog ownership, not the
  template. Auto-submitting from a row the guard could not see is precisely the class of
  defect this workstream exists to remove.
- The capability is preserved, not lost: the rendered prompt is in the composer and `Enter`
  sends it. What is lost is one keystroke of convenience, in exchange for the user being able
  to read and edit a prompt before an agent acts on it.

Invariant I4 ("no identity change — the seven keep the names users type") holds: every name,
alias, description and template string is unchanged.

## 5. Guard changes, with its self-test

`scripts/check_command_catalog_ownership.py`:

1. `TUI_COMMAND_RE` gained `Process`, `Plugin` and a catch-all `Unclassified` alternative.
2. `parse_tui_commands` returns every static composer row instead of filtering to `Builtin`.
3. `check_same_set` builds `by_spelling` from each catalog command's name and aliases and
   resolves each row's name against it, reporting `no catalog identity` and `matches multiple
   catalog identities` separately. The old `snake_case(row.action)` key is gone.
4. `out_of_guard` is removed from `known_defects` and its manifest-coverage call is replaced by
   an `Unclassified` finding, so an arm the regex cannot classify is an error.
5. `--self-test` gained a class: `inject_unclassified_action_arm` rewrites `/help`'s action to
   `UnclassifiedTestAction` and requires the guard to reject it. The retired
   `remove_non_builtin_entry` class went with the defect class it proved.

Output: `command catalog ownership: clean`, and
`self-test passed: 16 injected defect classes were all rejected` (15 at M003; one replaced,
one added). `check_frontend_action_set.py`: `clean`.

`scripts/command_surface_census.py` was aligned with the same rule: it resolves a row by
spelling (`catalog_by_spelling`) and computes `out_of_guard` as rows whose name does not map to
exactly one command. Without that change the census and the guard would answer "is this row in
the catalog" two different ways.

## 6. Verification — local only

```
scripts/verify.sh quick                       ==> Quick verification passed.
cargo test -p codegg-tui --lib                3337 passed, 0 failed, 1 ignored
cargo test -p codegg-core --lib               1067 passed, 0 failed
cargo test -p codegg --lib -- daemon_commands   23 passed, 0 failed
cargo test -p codegg --test core_daemon -- command_catalog_m007d  12 passed, 0 failed
cargo test -p codegg-tui --lib -- catalog_frontend_command_dispatch_tests  2 passed
cargo fmt --all -- --check                    clean
python3 scripts/check_command_catalog_ownership.py --self-test  16 classes rejected
```

### 6.1 Pre-existing failures, verified as pre-existing

`cargo test -p codegg-tui --test tui_render` reports **1249 passed, 8 failed**. The same eight
failures reproduce at `97d79487c` with this milestone's diff stashed, so none is attributed to
M005:

`invariants::baseline::the_recorded_i4_baseline_is_exactly_what_the_harness_measures`,
`invariants::vocabulary::the_recorded_hint_of_every_surface_is_what_it_renders`,
`tui_agents_panel::bare_agents_opens_the_agent_dialog`, four
`tui_panel_docking::*` members, and `tui_side_panels::walking_the_panel_list_loads_the_panel_it_lands_on`.

They are recorded here rather than fixed: they are outside this milestone's scope, and the
same list is the standing state of the `tui_render` family on this worktree.

### 6.2 Two stale count pins, corrected

The widened catalog made two projection tests stale. Both asserted the pre-M005 counts and
both were corrected with the previous value recorded in place, per those files' own
convention:

| Test | Before | After |
|---|---|---|
| `tests/core_daemon/command_catalog_m007d.inc` — `command_catalog_carries_the_reviewed_classification` | 131 ids / 157 forms / 57 frontend | **137 / 163 / 63** |
| `...command_catalog_publishes_the_daemons_serve_ability` and `..._publishes_the_action_of_every_frontend_effect` | 57 frontend forms | **63** |
| `codegg-tui` `command_route_tests::a_frontend_effect_is_dispatched_from_the_declared_action` | 57 | **63** |

`python3 scripts/check_comment_budget.py` passes with **no re-bank**: the added prose was
trimmed to fit the existing ceiling rather than raising it, because no code was deleted here
to move the ratio.

## 7. Capability review

Nothing became unreachable. Every dialogs' panel, every template's rendered prompt and every
alias is the same object it was; `dialog_template_process_actions_bypass_builtin_switch` and
the two new `catalog_frontend_command_dispatch_tests` assert the four dialogs open and the two
templates draft. The guard now fails on a row it cannot classify instead of ignoring it, which
removes a class of silent invisibility rather than adding one.

## 8. Documentation

`architecture/command.md`: the five catalog-bearing arms, the name-keyed ownership rule, the
`FrontendEffect` → `FrontendAction` requirement, the template draft rule (the old "add rendered
text as user message / trigger agent processing" steps are gone), and the live counts moved to
137 commands / 163 forms / 100 daemon-effect / 63 frontend-effect with a dated re-verification
entry. The addendum's §4 owner note and §7 M005 objective now describe catalog entry rather
than "either enter the catalog or be declared in a recorded set" — that alternative was the
defect. Its §12 row reads `implemented locally; closure pending` and its dependency prose now
distinguishes accepted decisions from unmet milestone dependencies.

## 9. The single closure condition

**Hosted CI has never run for this worktree.** Every line of evidence in §6 is local. Under
`plans/003-planning-process.md` that is not enough to write `closed`, so this record is
`conditionally closed`; promoting it requires a CI run at or after `6414a63e3`.

## 10. Dependency note

The addendum's §12 table lists M004 as M005's dependency. That line is stale: M005's content
touches the composer's dialog and template rows and nothing in the four clusters M004 owns, and
this milestone landed first without reordering anything M004 must then read. The line is
recorded here rather than edited out of the table, because dependency lines are planning
records and a silent edit would hide that sequencing differed from the plan. M004's own
dependency on M003 (delete-then-fold) is unaffected.