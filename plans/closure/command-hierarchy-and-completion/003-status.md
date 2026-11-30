# Command Hierarchy M003 — Two-Level Family Migration: closure record

Status: **conditionally closed** (2026-11-30)
Base: `b77184a67`
Plan: `plans/implementation/command-hierarchy-and-completion/003-two-level-family-migration.md`

## 1. Result

Twenty leaf ids became twenty forms of eight parents, and three of the eight
parents were renamed rather than folded. The catalog went from **108 to 88
identities** while the form count did not move at all: every leaf carried exactly
one empty form, and each of those became one named form on its parent.

| family | before | after | forms (kind) |
|---|---|---|---|
| `/memory` | `memory` + `memory_remember`, `memory_search` | one id | 6 — ``, list, forget, consolidate, search, remember (all daemon) |
| `/chat` | `chat` + `chat_read`, `chat_send` | one id | 6 — `` (frontend), actions, history, read, send, sync (daemon) |
| `/terminal` | `terminal` + `terminal_list`, `terminal_send` | one id | 7 — ``, show, focus (frontend), attach, resume, list, send (daemon) |
| `/shell` | `shell` + `shell_rerun` | one id | 5 — list (frontend), show, expand, kill, rerun (daemon) |
| `/plugin` | `plugins` + six `plugin_*` | one id, **renamed** | 7 — ``, doctor, info (frontend), disable, enable, install, remove (daemon) |
| `/research` | `research` + three `research_*` | one id | 4 — `` (daemon), open, runs, show (frontend) |
| `/skill` | `skills` + three `skill_*` | one id, **renamed** | 4 — `` (frontend), promote, proposal, proposals (daemon) |
| `/habit` | `habits` + `habit_dismiss` | one id, **renamed** | 2 — ``, dismiss (both daemon) |

Measured with `python3 scripts/command_surface_census.py --json`:

    catalog_ids 88        builtin_rows 82      composer_rows 88
    forms 147             daemon 86            frontend 61
    effect_rows 85        effect_ids 44
    unserved_daemon_effect_forms 1            (only start_turn, M002's)
    unserved_via_send_command 0               stubs 0
    duplicates []         out_of_guard []      unexecutable_rows 0

Catalog version **11 → 12**. All four mixed-kind families (`chat`, `terminal`,
`plugin`, `research`) carry both kinds inside one identity, which is what M001's
per-form `kind` was for; none of them inherits a kind from its parent.

## 2. Four of the plan's claims were stale, and one changed the work

1. **Counts.** The plan measured at `cf2edc632`: *159 catalog names, 88
   hyphenated, 80 rows across nine families*. At this base the catalog held
   **108** ids, **32** hyphenated row names and **20** leaves in **eight**
   families. `consolidation M004` had already created the `/memory`, `/chat`,
   `/terminal` and `/shell` parents, and `consolidation M003` had already
   collapsed `/lsp` to 17 flat forms — so `/lsp` had no hyphenated leaves left
   and this milestone has eight families, not nine.
2. **The dispatcher did not need a form parameter.** Plan §3: *`App::
   dispatch_builtin_command(action, argument)` takes no form. It must gain one.*
   It must not. Form resolution is catalog-driven through
   `command_route::split_form(command_id, tail)`, a longest-declared-prefix
   match, and four family arms already called it in production. This milestone
   finished a shipped pattern instead of introducing one, which is why it
   needed no schema change and no signature change.
3. **The rewrite was 65 references, not 246 or 327.** Method: exact-quoted
   string literals naming a retired spelling across `src/`, `crates/`, `tests/`
   and `examples/`. The plan's two figures were taken at a much larger catalog.
4. **No production form contains a space after this milestone.** Plan §3
   records zero space-delimited forms and §10 asks this milestone to ship one.
   Every fold here is a single token, so the first space-bearing form is M004's
   `/lsp cache clear` and the multi-segment proof belongs to it.

## 3. The mechanism was already there, which is the milestone's real finding

`split_form` resolves a typed tail against the catalog's declared paths and
returns `(form, rest)`, so a spelling the catalog does not declare can never be
dispatched. `B::Chat`, `B::Memory`, `B::Shell` and `B::Terminal` already used it.
Completing the eight families therefore needed only: delete the leaf
descriptors, add one form to each parent, delete the leaf variants and arms,
and route the surviving arm's `rest` to the handler the leaf used. The handler
bodies are unchanged; what changed is which arm calls them.

One authority table is keyed the same way and had to move with the fold:
`frontend_action.rs` declares each `FrontendAction`'s `forms` as
`(command_id, form)` pairs, which `action_for_form` resolves. Five declarations
were re-keyed (`ShowPluginDoctor`, `ShowPluginInfo` → `plugin`; `ShowResearchRuns`,
`OpenResearchRun`, `ShowResearchSection` → `research`). A missed key does not
fail loudly: `route_for` falls through to `NotServed` and the frontend arm is
never reached.

## 4. The three renames are user-visible, and that is the point

`/plugins`, `/skills` and `/habits` no longer resolve. The owner's accepted
decision is a singular parent, and an alias would keep the second spelling alive
in the resolver — the crowding this migration exists to remove. Pre-existing
aliases survive because they were never ids: `/plugin-list` and `/plugin-ls`
still resolve to `plugin`, and `/skills-refresh` still aliases `reload`.

`retired_leaf_spellings_and_renamed_parents_are_unknown`
(`command_tree.rs`) asserts all **23** retired spellings resolve
`Resolution::Unknown` — the 20 leaves and the three renames.

## 5. Observer authority did not widen

The allowlist was already form-gated for the families `/lsp` and `/review` had
folded. Six more ids joined it, and the rule applied is *only the forms the
pre-fold list named stay allowed*:

| id | allowed forms | why |
|---|---|---|
| `terminal` | `list`, `show` | `/terminal-list` and `/terminal-show` were allowed |
| `chat` | ``, actions, history, read, send, sync | `/chat`, `/chat-read`, `/chat-send` were allowed |
| `memory` | ``, list, search | `/memory`, `/memory-list`, `/memory-search` were allowed |
| `habit` | ``, ready | `/habits` was allowed |
| `plugin` | ``, info, doctor | `/plugins`, `/plugin-info`, `/plugin-doctor` were allowed |
| `research` | open, runs, show | bare `/research` stays **blocked** — it starts a run |

The mutation-bearing forms stay blocked in every family: `terminal send`,
`memory remember`, `memory forget`, `memory consolidate`, `habit dismiss`,
`plugin enable/disable/install/remove`, `skill promote/proposal/proposals`,
`shell kill`, `shell rerun`. A fold that widened authority would be the
cheapest defect to ship here, and the regression test asserts both directions.

## 6. Acceptance criteria

| # | criterion | state |
|---|---|---|
| 1 | no command id is a variant of another (guard-proven) | **not met** — see below |
| 2 | no retired spelling resolves (guard-proven, plus a test per id) | test met; guard deferred to M006 |
| 3 | every surviving form is served or a declared frontend effect | met, modulo the pre-existing `start_turn` |
| 4 | one production form containing a space resolves end to end | **not met** — no fold here is multi-token; M004 ships it |
| 5 | `scripts/verify.sh quick` exits 0 | met, local only |

**Criterion 1 cannot be met by this milestone.** Four variant pairs survive and
none is in the eight families: `models_refresh`/`models`, `stop_observing`/`stop`,
`task_del`/`task`, `tui_stats`/`tui`. Folding them is the top-level-budget work
of M005; the alternative — shipping the rule with an exemption list — is the
blessed second list this workstream has rejected twice. So the rule is not
added yet, because a guard that fails on a clean tree protects nothing.

**Criterion 2's guard half is M006's.** A retired spelling cannot be detected
statically without a recorded retirement list, and M006 owns both the list and
the retired-spelling rule. What M003 delivers is the runtime assertion over all
23 spellings, which is the property the guard would check.

## 7. One behaviour delta

`/skill proposals <extra>` now falls to the family's usage warning. The deleted
`B::SkillProposals` arm ignored its argument entirely, so an argument was
silently discarded; the form arm requires an empty `rest`. Refusing an argument
the old arm ignored is the safer of the two, and it is recorded here because it
is visible.

## 8. Verification

    python3 scripts/command_surface_census.py --json        88 ids / 147 forms
    python3 scripts/check_command_catalog_ownership.py      pass
    python3 scripts/check_frontend_action_set.py            pass
    python3 scripts/check_audit_coverage.py                 pass
    python3 scripts/check_comment_budget.py                 pass (no re-bank)
    cargo fmt --all -- --check                              pass
    cargo test -p codegg-core --lib command_catalog          8 passed
    cargo test -p codegg-core --lib command_tree             9 passed
    cargo test -p codegg --lib daemon_commands              24 passed
    cargo test -p codegg-tui --lib command_route            32 passed
    cargo test -p codegg-tui --lib completion               79 passed
    scripts/verify.sh quick                                 pass (local)

The comment budget needed no bank: the two Rust ratio findings were cleared by
trimming comments this change added plus one shortened rationale line. The
workspace-wide rustfmt check matters here because `cargo fmt -p` does not cover
root-package files, and this change edits `src/core/daemon_commands.rs`.

`tui_render`'s 8 failures and `core_daemon`'s 2 `identity_live_execution_audit`
failures are pre-existing and were not attributed here; neither family was
re-run for this milestone beyond the rail members the scoped filters selected.

## 9. Documentation

`architecture/command.md` (built-in rows 108 → 82, identities 108 → 88, the
mixed-kind family rule, the three renames), `architecture/memory.md`,
`architecture/human_shell.md`, `architecture/tui.md`, `docs/tui.md`, and the
`human-shell` skill guide. Two test doc comments still named `/memory-search`
and `/shell-show` and were corrected; neither is a live assertion.

## 10. What this milestone did not do

- No guard rule for variant ids or retired spellings (criteria 1 and 2 above).
- No space-bearing form and no multi-segment proof (criterion 4) — M004.
- No fourth level, no group descriptions (`/lsp`'s groups are M004's).
- No change to what any sub-command does.