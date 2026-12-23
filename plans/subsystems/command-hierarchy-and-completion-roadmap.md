# Command Hierarchy and Completion Roadmap

Status: proposed

Repository baseline: `77f32ebe` (2026-11-28).

Long-term references:

- `plans/000-long-term-specification.md` — command-catalog ownership.
- `plans/001-terminology-and-domain-model.md` — `### Command`.

Related ADRs (constraints, not reopened):

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` — the catalog is
  the single authority; this roadmap adds schema to that catalog and changes nothing
  about who owns it.
- `plans/adrs/ADR-0056-daemon-lsp-command-and-runtime-control-surface.md` — the LSP
  surface this roadmap re-spells.
- `plans/adrs/ADR-0057-daemon-plugin-catalogue-ownership.md` — the plugin kind split is
  preserved by the per-form capability this roadmap introduces.

Sibling workstream:

- `plans/subsystems/command-surface-consolidation-corrective-addendum.md` decides **which**
  commands survive. This roadmap decides **how the survivors are spelled and discovered**.
  It supersedes that plan's list-rule milestones (see §7.5).

## 1. Purpose and ownership boundary

The composer is the product's command surface, and it is presented as one flat list of
160 built-in rows filtered by a fuzzy match against hyphenated names. The target is a
**tree**: one top-level command per capability family, space-delimited sub-command paths,
a list that narrows level by level, `Tab` to complete, wrap-around navigation, and
alphabetical order.

Concretely, `/memory` should show `forget`, `list`, `remember`, `search`; `/memory s` should
filter to `search`; `Tab` should fill it; `/lsp preview apply` should narrow once after
`preview` and again after the space.

Ownership boundary: the catalog schema (`crates/codegg-core/src/command_catalog.rs`), a new
shared path/tree projection in `codegg-core`, the TUI composer's completion and resolution
path (`App::completion_rows`, `App::accept_completion`, `App::handle_slash_command`, the
popup renderer), and the catalog ownership guard. Not owned: which commands exist (the
consolidation workstream), the panel and keymap surfaces, the transport, and the desktop
frontend's own rendering.

## 2. Work classification

### Invariants

- **I1 a family is one name plus paths.** A command's variants are sub-command paths, not
  sibling names. A hyphen stays legitimate *inside* a single name (`/security-review` is a
  review about security, not a variant of `/security`), so the rule is not a blanket ban:
  every surviving hyphenated top-level name is recorded in an allowlist with a one-line
  reason, and the guard rejects a hyphenated name that is not on it. That is what prevents a
  second `/lsp`.
- **I2 resolution is total and unique.** Every catalog form path resolves from typed text
  to exactly one `(command_id, form_path, remaining_arguments)`. No input resolves to two
  forms, and no form is unreachable. There is no compatibility spelling: a retired
  hyphenated name resolves to nothing and is reported as an unknown command.
- **I3 the list is per level.** With no text after a space, the list shows the current
  level's children only; it never shows descendants of a different branch.
- **I4 order is alphabetical and stable.** Within a level, rows sort by display name
  case-insensitively, with a deterministic tiebreak.
- **I5 navigation wraps.** Down from the last row selects the first; up from the first
  selects the last.
- **I6 `Tab` completes, `Enter` runs.** `Tab` replaces the segment being typed with the
  highlighted node and does not execute anything. `Enter` runs a leaf, and on a parent it
  narrows instead.
- **I7 a missing argument says what is accepted.** A leaf whose form requires an argument
  and was given none prints `accepted args: <argument_hint>` rather than doing nothing.

### Capabilities

- A hierarchical composer surface for every migrated family.
- `Tab` completion, wrap-around, alphabetical order.
- A bounded top-level list: a bare `/` shows the top-level commands only, and a space
  reveals that command's sub-commands.

### Infrastructure

- A tree projection derived from the catalog in `codegg-core`, shared by every frontend so
  a second frontend does not re-derive the hierarchy.
- Per-form capability, summary and path on `CommandForm`.

### Polish

- Breadcrumb in the popup border, count of hidden rows, and the first-class summaries that
  make a sub-command list self-describing.

## 3. Non-goals

- No new completion widget and no return of the retired command palette. The one popup that
  exists gains a level-aware filter.
- No change to which commands exist. Deletion and consolidation are the sibling
  workstream's decisions; this roadmap consumes them.
- No ADR. ADR-0052 already says the catalog is the single authority; this work adds fields
  to that catalog and a derived projection over it.
- No second catalog, and no frontend-side path table. A path table in the TUI would be
  exactly the defect ADR-0052 and `check_command_catalog_ownership.py` exist to prevent.
- No desktop frontend implementation. The desktop consumes the same catalog; wiring its
  palette to the shared tree is a follow-up with its own evidence.
- No keybinding change outside the composer: `Tab` is bound only while the slash popup is
  open in Insert mode.

## 4. Current state

Verified at the baseline, in the composer's own code:

1. **The list is flat.** `slash_completions` is rebuilt from `CommandRegistry::commands()`
   with one item per row: the full hyphenated name and a description. There is no tree and
   no notion of a level.
2. **The filter is fuzzy over the whole label, and a space kills it.** `completion_rows`
   scores `fuzzy_score(filter, item_name)` where the filter is the raw text after `/`,
   spaces included. No label contains a space, so the trailing space can never be consumed;
   `fuzzy_score` returns 0 when the query is not fully consumed, so **every** row scores 0
   and the popup falls to `No results`. Typing a space after any command — that is, starting
   to type an argument — empties the list today. That is the single largest usability defect
   in the surface, and it is why the flat list cannot simply be re-sorted into shape.
3. **The window is eight rows.** The popup renders `max_h = 8` and scrolls, so the
   complaint is a 160-item list behind an eight-row window, not 160 rows on screen. The
   list's length is the defect; the window size is not.
4. **No alphabetical order.** On an empty filter every row scores `usize::MAX` and the
   registry's declaration order survives; on a non-empty filter rows sort by score with no
   tiebreak. Neither is alphabetical.
5. **No wrap-around.** Six selection sites clamp: down stops at `max_sel`, up stops at 0.
   Three of them are the same movement block duplicated.
6. **`Tab` does nothing in the composer.** `accept_completion` is reached from `Enter` at
   two sites; `Tab` is bound only in a dialog and in the project picker.
7. **Parsing takes one token.** `handle_slash_command` resolves the first whitespace token
   by name or alias and hands the whole trimmed text to `execute_command` as the argument.
   Nothing resolves a second or third token into a sub-command.
8. **The schema is nearly ready.** `CommandForm` already carries `form`, `kind`,
   `argument_hint` and `argument_required`, and the daemon's effect table is keyed by
   `(command_id, form)`. A space-delimited form is representable today.
9. **One schema gap blocks a full merge.** `capability` sits on `CommandDescriptor`, not on
   `CommandForm`. Merging a mixed-kind family under one id — `/chat` is a frontend effect
   while `/chat-send` is a daemon effect; `/terminal` and `/plugins` are the same shape —
   needs capability per form.

## 5. Target architecture

- **`CommandForm` gains** `summary` (one line, for the sub-command list) and `capability`,
  and its `form` is documented as a space-delimited path whose empty value is the command
  itself. `form` remains the wire key, so the effect table and `CommandExecute` keep their
  shape. There is no second spelling field: a retired name is simply gone.
- **`codegg-core::command_tree`** derives a trie from `the_catalog()`: nodes carry a
  segment, a command id, a summary, a kind, and children. It exposes the top level, the
  children of a path, and `resolve(input) -> Option<Resolution>` returning the command id,
  the form path, and the bytes left for the argument. It is a projection, not a second
  catalog: its only input is `the_catalog()`.
- **The composer** holds the tree, filters at the current level, sorts alphabetically,
  wraps, and binds `Tab` to complete the highlighted node.
- **The parser** resolves the longest matching path prefix, then treats the rest as the
  argument. `/memory search x` resolves to `memory` + `search` + `x`; `/memory-search` is an
  unknown command.

## 6. Dependency graph

- **M001 (schema and tree)** — hard dependency of everything else. No user-visible change.
- **M002 (completion UX)** — depends on M001. Alphabetical order, wrap, `Tab`, per-level
  filtering.
- **M003 (two-level family migration)** — depends on M001 and on the consolidation
  workstream's dispositions for those families. Interface dependency: M001's path and
  per-form capability.
- **M004 (LSP three-level)** — depends on M003 for the migration mechanics and on the
  consolidation workstream's decision D1 (which LSP workflows survive).
- **M005 (top-level budget)** — depends on M003 and M004, because the top-level count is
  only measurable after the families collapse.
- **M006 (docs, guard, parity note)** — depends on M005.

Operational note: every milestone that edits the catalog bumps its version once, and no two
milestones edit `command_catalog.rs` concurrently.

Cross-workstream sequencing (recorded 2026-11-28): **M003 and M004 run after
`command-surface-consolidation-corrective-addendum.md` §7 M003 and M004 have landed their
deletions.** That addendum's §4.3 splits the same descriptors' fates between **delete** (a
row is removed) and **fold** (a row becomes an argument form here). The fold is this
workstream's work; the delete is not. Running a fold first destroys the ids the delete list
names, so the deletion stops applying and nothing turns red — cite §4.3's `fold` and `keep`
rows as the authoritative input, and treat any name it marks `delete` as absent rather than
absent-minded.

## 7. Milestones

### 7.1 M001 — Schema and shared tree

Class: **infrastructure**. Objective: the catalog can express a hierarchy, and one shared
projection resolves typed text to a form.
Plan: `plans/implementation/command-hierarchy-and-completion/001-catalog-schema-and-command-tree.md`.
Exit: `command_tree` resolves every declared path, rejects a leaf that is a prefix of
another path, and resolves nothing that the catalog does not declare; no composer behaviour
changes yet.

### 7.2 M002 — Completion UX

Class: **capability**. Objective: the popup becomes level-aware, alphabetical, wrapping,
and `Tab`-completable.
Plan: `plans/implementation/command-hierarchy-and-completion/002-level-aware-completion.md`.
Exit: with `/agents ` the list shows its declared children alphabetically; `Tab` fills the
highlighted segment; down past the last row returns to the first; a recorded frame proves
each. The `/memory ` demonstration moves to M003, which creates memory's children.

### 7.3 M003 — Two-level family migration

Class: **capability**. Objective: `/memory`, `/chat`, `/terminal`, `/shell`, `/plugin`,
`/research`, `/skill`, `/habit` become one visible name each with space-delimited
sub-commands, and the parent id absorbs its variants.
Work: delete the leaf ids and their effect-table rows rather than aliasing them, rewrite the
`(command_id, form)` keys for the absorbed forms, collapse `BuiltinSlashAction` to one
variant per parent, pass the resolved form into `dispatch_builtin_command`, and rewrite the
test fixtures that name the old spellings. There is **no legacy support**: at the baseline
246 in-repo references type a hyphenated name (mostly TUI test families — security review,
chat collaboration, nested runtime dispatch, presence observation), and they are migrated in
the same change.
Exit: no command id is a variant of another; no retired spelling resolves; the guard fails
if either property breaks.

### 7.4 M004 — LSP three-level

Class: **capability**. Objective: `/lsp` with `preview apply|clear|refresh|show`, `server`,
`cache`, `repair`, `review`, and its siblings, proving a three-segment path.
Depends on the consolidation workstream's M003, which makes `/lsp` one id with **flat**
forms: it deletes the nine unserved rows and folds the ten diagnostics plus D1's seven agent
workflows. This milestone then **adds the second level** by grouping those flat forms under
`preview`/`server`/`cache`/`repair`/`review`. The two are sequential — neither may hold
`command_catalog.rs` while the other does.
Exit: `/lsp cache clear` narrows twice and runs, with a recorded frame showing both steps, and
a catalog assertion that a three-segment form under `/lsp` carries a served leaf.

**The `preview apply` assertion is withdrawn (2026-11-28).** This exit used to require
`/lsp preview apply` to exist as a three-segment form with a served leaf. That contradicts the
consolidation addendum's §4.3 delete list, which removes `lsp-preview`, `lsp-preview-apply`,
`lsp-preview-clear`, `lsp-preview-refresh` and `lsp-previews` as duplicate or unexecutable — so
M004 would have had to resurrect five rows its predecessor deleted, which the delete-then-fold
rule forbids and which would re-add the duplication the consolidation exists to remove. The
`preview` group is therefore empty unless the consolidation milestone's closure record says the
preview surface survived, in which case the group is built from what survived and the assertion
is re-derived rather than restored. Prove the nesting on `cache clear` and `repair local`, both
served by then.

### 7.5 M005 — Top-level budget

Class: **capability + polish**. Objective: a bare `/` lists the top-level commands and
nothing else. The measured set is **88 top-level command names**. Method:
`codegg_core::command_tree::top_level().len()` returns 88; this is cross-checked against
the 88 canonical names in `the_catalog().commands` and `catalog_ids: 88` from
`python3 scripts/command_surface_census.py --json`. These are command identities, not
composer-row or form counts; the census separately reports 82 built-in rows, 88 composer
rows, and 147 forms (86 daemon, 61 frontend).

M003 reduced its pre-fold catalog of 108 identities by folding 20 leaf ids into existing
family commands (`108 - 20 = 88`). M004 changed seven LSP form paths but no identities,
so the measured top-level set remains 88. The twelve surviving hyphenated names and their
verified reasons are recorded in `docs/command-hyphen-allowlist.toml`. Examples that must
not merge: `/stop-observing` stops following another session, while `/stop` interrupts
the active turn; `/models-refresh` refreshes discovery while `/models` opens model
selection.

**Superseded in part, 2026-12-01 — one pair only.** The owner reversed the `/models-refresh`
example above: it becomes the `refresh` form of `/models`, and the hyphenated spelling retires
with its `docs/command-hyphen-allowlist.toml` row. The other eleven rows and the rest of this
paragraph stand unchanged. The reversing line is
`plans/subsystems/command-surface-projects-and-worktree-corrective-addendum.md`; its
implementation plan is
`plans/implementation/command-surface-projects-and-worktree-corrective/002-models-refresh-form-fold.md`.
This document is otherwise not rewritten; it is history.

Work: a bare `/` lists exactly the command names — alphabetically, never a sub-command,
form or navigation group. After M003 and M004 the top level is the command set, and a space
reveals that command's children. The tier split an earlier revision proposed
(`primary`/`extended`) is **withdrawn**: the top level is the command set, not a curated subset.
Curation is deferred, not built. **This milestone supersedes**
`command-surface-consolidation-corrective-addendum.md` §7 M005's list-rule half and its
M006 entirely: ordering is alphabetical, not grouped by domain.

Exit: a bare `/` lists exactly the 88 top-level names, a test asserts no form or sub-command
appears at that level, and the measured count is recorded.

### 7.6 M006 — Documentation, guard, parity note

Class: **polish + invariant**. Objective: the hierarchy is documented and guarded, and the
desktop's follow-up is recorded.
Work: `architecture/command.md`, `docs/tui.md`, the guard's new assertions, and an explicit
statement of what the desktop must do when it adopts the tree.
Exit: the guard fails on a hyphenated name absent from the allowlist, a duplicate path, an
unreachable form, or a retired spelling that still resolves; docs describe the tree.

## 8. Cross-cutting requirements

### Storage and migration

None. No table, no migration, no layout bump.

### Protocol and compatibility

`CommandExecute` already carries `(command_id, form, argument)`, so the wire shape does not
change; the values do. Each catalog edit bumps the catalog version once, and a stale
version is already refused. **A retired hyphenated spelling resolves to nothing.** There is no legacy support: the id
is deleted rather than aliased, so a typed `/memory-search` hits the tree's `Unknown` arm and
the composer says so. This contradicts what an earlier revision of this section said (a
spelling that "resolves for at least one release"); the owner's 2026-11-28 answer replaced
that, and the reason is that an alias keeps the second name alive in the resolver — the very
crowding the migration exists to remove.

### Security and authorization

The daemon validates the form it receives and refuses an unserved form, so a path the
frontend can type but the daemon does not serve is a typed refusal, not an execution. A
sub-command must not become a way to reach a form no authorization covers: capability moves
to the form in M001 precisely so a merged family keeps per-form authorization.

### Concurrency, cancellation, and recovery

No runtime path changes. Completion is local UI state; a resolution failure is a message
in the composer, not a turn.

### Observability and audit

No new event. The composer already logs completion state under `debug-logging`.

### Documentation and operations

`architecture/command.md` gains the path/tree contract; `docs/tui.md` gains the composer
keys (`Tab`, wrap) and the level behaviour.

## 9. Verification strategy

- Unit tests on the tree: shape, alphabetical order, wrap-around index arithmetic, and
  prefix collisions.
- A property test over `the_catalog()`: every form path resolves, no two paths collide, no
  hyphenated name is missing from the allowlist, and no retired spelling resolves.
- TUI tests: `/memory ` lists exactly memory's children in alphabetical order; `Tab` fills
  the segment without executing; down-from-last selects the first.
- One `tui-test` receipt for `/lsp preview apply`, with both narrowing steps captured.
- `scripts/verify.sh quick`, and the ownership guard's new assertions in it.

## 10. Risks and decision points

### Resolved by the owner on 2026-11-28

- **D1 — full schema change.** One id per top-level command; variants are forms. There is no
  presentation-only option, because hiding children under a retained id-per-variant is the
  shape that produced 26 `/lsp` rows. Every leaf id, effect-table key and dispatch action
  moves.
- **D2 — no legacy.** No compatibility spellings and no `legacy` field. Retired names are
  removed outright, including the 246 in-repo test references that type them. The rationale
  is that 167 commands never built muscle memory, and the only in-repo consumers are our own
  fixtures; `tui-test` is the external harness that drives the TUI, not a slash command.
- **D3 — top level only.** A bare `/` lists top-level commands; a space lists that command's
  sub-commands. There is no curated primary tier; the top level is the command set, and
  further curation is deferred rather than built.
- **D4 — `Tab` only while the popup is open.** The editor's own `Tab` is untouched
  everywhere else, so Insert-mode typing cannot be hijacked.
- **D5 — a parent typed alone.** `Enter` on a parent lists its children; a leaf that needs
  an argument and got none prints `accepted args: <hint>`. Nothing guesses a default leaf.

### Resolved on 2026-11-28

- **Consolidation D1** — the seven `/lsp` agent-workflow commands are folded into `/lsp`
  forms, so M004 can finish.
- **Plugin family naming** — canonical `/plugin` with a `list` default form; the `/plugins`
  spelling is retired.
- **Skill and habit family naming** — `/skill` and `/habit` are the parents; `/skills` and
  `/habits` are retired.
- **Risk: a sub-command shadows an argument.** A command that takes free text (`/agent
  <name>`, `/memory remember <text>`) must keep its argument boundary; the resolver takes
  the longest declared path and never consumes a token that no form declares.
- **Risk: alphabetical order fights discoverability.** Alphabetical is the requested rule;
  the mitigation for related commands is the family name, not grouping.

## 11. Completion definition

1. No command id is a variant of another; a surviving hyphenated name is on the allowlist.
2. `/name ` lists that command's sub-commands alphabetically, and `/name pr ` narrows
   within them.
3. `Tab` fills the highlighted node and executes nothing; it is bound only while the popup
   is open.
4. Navigation wraps in both directions.
5. No retired spelling resolves.
6. A bare `/` lists top-level commands only, and a space reveals one command's children.
7. A leaf missing a required argument prints `accepted args: <hint>`.
8. The guard proves 1, 2, 5 and 6.

**On the count.** This workstream completes when the *identity* property holds — one id per
top-level command, its surviving names as forms. That is 6 ids across the six clusters the
consolidation addendum describes, not the 25 *rows* its §11 records at its own exit. The two
numbers measure different things and both are correct: 25 rows are what survives before
families collapse into ids, and 6 ids are what exists afterwards with 25 paths beneath them. A
closure record states which one it measured.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| M001 schema and shared tree | closing | `plans/implementation/command-hierarchy-and-completion/001-catalog-schema-and-command-tree.md` | — | — |
| M002 completion UX | closing | `plans/implementation/command-hierarchy-and-completion/002-level-aware-completion.md` | — | — |
| M003 two-level family migration | ready | `plans/implementation/command-hierarchy-and-completion/003-two-level-family-migration.md` | — | consolidation M003/M004 deletions must land first |
| M004 LSP three-level | ready | `plans/implementation/command-hierarchy-and-completion/004-lsp-three-level.md` | — | M003; consolidation M003 |
| M005 top-level list rule | ready | `plans/implementation/command-hierarchy-and-completion/005-top-level-budget.md` | — | M003, M004 |
| M006 documentation, guard, parity note | ready | `plans/implementation/command-hierarchy-and-completion/006-documentation-guard-parity.md` | — | M005 |

M001 and M002 have landed and are **closing**: the catalog carries per-form `summary` and
`capability`, a `command_tree` with a total resolver, and the composer's popup completes that
tree with `Tab`, wrap and a breadcrumb; `cargo test -p codegg-tui -- completion` and the
`tui_render` family carry the evidence, and local `scripts/verify.sh quick` is green at
`01cdd599f`. Neither is `closed` — a landed commit is not closure evidence, and no
`plans/closure/command-hierarchy-and-completion/00N-status.md` exists. The owner resolved D1–D5
on 2026-11-28, so M003 is unblocked as a *decision*; what it lacks is a bounded acceptance. All six rows now have a handoff document. M001 and M002 were planned and landed; M003–M006
received plans on 2026-11-29 against baseline `cf2edc632`, and writing them corrected the
roadmap in three places rather than restating it: §7.4's `/lsp preview apply` exit is withdrawn
because the consolidation milestone deletes those rows, §8 no longer promises a compatibility
release for a retired spelling, and M005 turns out to be a measurement milestone because
`resolve_in` already returns a level-0 prefix for a bare `/`. Read the plan before the prose: a
milestone dispatched from roadmap prose alone has stalled twice in this workstream.
