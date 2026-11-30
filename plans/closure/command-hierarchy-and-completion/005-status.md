# Command Hierarchy M005 — Top-Level Budget: closure record

Status: **conditionally closed** (focused local verification; no hosted CI)
Base: `f98fbdbfe`
Plan: `plans/implementation/command-hierarchy-and-completion/005-top-level-budget.md`

## 1. Result

The bare slash lists the complete level-zero command set, alphabetically, with no
form or navigation group at that level. The implementation already satisfied this
contract; this milestone adds regression tests and records the measured count and
the surviving hyphenated names. No resolver, catalog, dispatch, or effect-table
production logic changed.

## 2. Count and method

| measurement | method | count |
|---|---|---:|
| top level | `codegg_core::command_tree::top_level().len()` | 88 |
| catalog command names | number of canonical `name` values in `the_catalog().commands`; the level-zero test compares the full candidate-name vector with this vector | 88 |
| census identities | `catalog_ids` from `python3 scripts/command_surface_census.py --json` | 88 |

All three measurements agree. The census also reports 147 forms (86 daemon,
61 frontend), 85 effect rows, one unserved daemon form (`start_turn`),
`duplicates: []`, and `out_of_guard: []`. Its output is unchanged from
the assigned baseline figures.

Arithmetic context: before M003, the catalog held 108 identities; M003 folded
20 leaf identities into existing parents (`108 - 20 = 88`). M004 changed seven
form paths without changing identity count.

## 3. Regression tests

- `level_zero_candidates_equal_catalog_command_names` — bare-slash level-zero candidates equal the canonical catalog-name vector; pins `top_level().len() == 88`.
- `parent_trailing_space_resolves_to_level_one_children` — `/lsp ` resolves to level one and the parent's children.
- `default_forms_are_empty_and_unspaced` — default forms stay exactly empty; other space-bearing forms remain allowed.
- `level_zero_ordering_is_alphabetical_and_stable` — consecutive `top_level()` reads are identical and alphabetically ordered.

## 4. Hyphenated-name allowlist

`docs/command-hyphen-allowlist.toml` is the canonical machine-readable M005
allowlist: 12 entries, each with its visible name, catalog id, and one-line reason.
The census independently reports exactly the same twelve hyphenated top-level names.
No entry is a missed family; the surviving operations have distinct meanings.

This manifest **supersedes M003 closure §6 acceptance criterion 1** ("no command id
is a variant of another"), which M003 recorded unmet because of the
`models_refresh/models`, `stop_observing/stop`, `task_del/task`, and
`tui_stats/tui` id-prefix pairs. M005 resolves the criterion by allowlisting
legitimate standalone names rather than folding unrelated operations: for example,
`/stop-observing` ends an observation while `/stop` interrupts the active turn;
`/models-refresh` refreshes discovery while `/models` opens model selection.
The contract is guarded by membership in this manifest, not by banning hyphens.

## 5. Documentation

- `architecture/command.md` records the top-level rule, count, and all three measurement methods.
- `docs/tui.md` states what the composer displays for bare `/`.
- Roadmap §7.5 replaces stale estimates with the measured count, method, and pre-M003 arithmetic.

## 6. Verification (local)

- `python3 scripts/command_surface_census.py --json` — pass; figures unchanged as recorded above.
- `python3 scripts/check_command_catalog_ownership.py` — pass.
- `python3 scripts/check_frontend_action_set.py` — pass.
- `python3 scripts/check_comment_budget.py` — pass.
- `CARGO_BUILD_JOBS=2 cargo test -p codegg-core --lib command_tree` — `test result: ok. 13 passed`.
- `CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib completion` — `test result: ok. 79 passed`.
- `CARGO_BUILD_JOBS=2 cargo fmt -p codegg -p codegg-core -p codegg-tui -- --check` — pass.
- `scripts/verify.sh quick` — **not run**; explicitly prohibited by the work order.

No hosted CI was run. The broader `tui_render` and `core_daemon` families
were not run; their known pre-existing failures were not touched or attributed to
this work.
