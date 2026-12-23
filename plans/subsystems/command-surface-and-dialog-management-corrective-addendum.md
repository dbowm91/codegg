# Command Surface and Dialog Management Corrective Addendum

Status: closed

Long-term references:

- `plans/000-long-term-specification.md` §4.2 (Explicit ownership), §4.6
  (Progressive disclosure).
- `plans/001-terminology-and-domain-model.md` §7 (Agent terms), §10 (Provider
  terms), `### Command`.
- `plans/002-long-term-roadmap.md` — the frontend parity phase.

Related ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (accepted;
  consumed).
- `plans/adrs/ADR-0045-command-syntax-and-execution-authority.md` (accepted;
  consumed).
- `plans/adrs/ADR-0077-command-form-argument-sources.md` (proposed; consumed by
  the `/worktree` surface only, not by this line).
- `plans/adrs/ADR-0078-agent-identity-across-scope-override-and-disable.md`
  (**accepted** 2026-12-02; gates M004).
- `plans/adrs/ADR-0079-checkout-scoped-preferences.md` (**accepted** 2026-12-02;
  gates M005).

Sibling lines this one corrects rather than reopens:

- `plans/subsystems/command-hierarchy-and-completion-roadmap.md` — owns nesting,
  the hyphen allowlist and the retirement manifest; this line consumes them.
- `plans/subsystems/command-surface-consolidation-corrective-addendum.md` — owns
  the `/lsp`, `/chat`, `/shell` family migrations.
- `plans/subsystems/agent-roster-roadmap.md` (closed 2026-11-28) — owns the
  roster axes; this line adds the management surface over them.
- `plans/subsystems/advisor-consultation-roadmap.md` (closed 2026-11-29) — owns
  the consultation; this line adds its per-checkout control.
- `plans/subsystems/tui-modularity-and-render-invariants-roadmap.md` — owns the
  dialog-frame primitive; this line makes every dialog adopt it.

## 1. Purpose and ownership boundary

One owner-requested pass over the TUI's command surfaces and dialog surfaces.
It owns:

- which commands exist, how they nest, and which spellings retire;
- the one dialog frame, and every dialog's conformance to it;
- what the `/models` dialog shows per model and how its input line is drawn;
- what the `/agents` surface is for (management, not selection) and the agent
  mutations it exposes;
- the `/advisor` command's forms and its per-checkout state;
- the `/themes` box's rows and its scroll and filter behaviour;
- the bottom status line's elements and their persisted selection.

It does **not** own: command classification (ADR-0045, ADR-0052), how a run is
placed in a checkout (ADR-0002), the agent roster axes (ADR-0068), the advisor's
consultation protocol (ADR-0067, ADR-0070), the worktree lifecycle (the
`command-surface-projects-and-worktree-corrective` line), or the renderer's cost
model (`tui-render-cost`). Those are consumed as interfaces.

The pass exists because a series of separately reported owner-visible defects
share one cause: a surface was added beside an existing one instead of into it. `/agent` beside
`/agents`; `/edit-undo` beside nothing; `/task-del` beside `/tasks`; `/tests`
beside `/test`; a hand-rolled footer beside `Section::hint`; a second agent
picker beside the management panel that already had every action; an advisor
status read beside no way to change it.

## 2. Work classification

### Invariants

- **I1 one dialog frame.** Every modal draws its outer edge and its hint through
  `Section`; no dialog re-derives the inset and no dialog paints its verbs as a
  body line where the frame offers a hint. (M002)
- **I2 one command identity per name.** No two top-level commands open the same
  surface; no retired spelling resolves. (M003)
- **I3 the catalogue is the command set.** Every change lands in the daemon
  catalog first, and the TUI, the desktop renderer and the guards agree with it
  in the same commit. (M003, M005)
- **I4 a preference has one scope.** A setting that is per checkout is stored
  per checkout and resolved by the daemon; no frontend holds a second copy.
  (M005, ADR-0079)
- **I5 a disabled agent is unreachable but not invisible.** Selection and
  spawning exclude it; management lists it. (M004, ADR-0078)
- **I6 one list grammar.** A filterable list uses the shared filter mechanics —
  a bounded query, the `NOR`/`INS` badge, the Esc ladder — and a list body never
  wraps, because a wrapped row is a visual row the window arithmetic cannot see.
  (M006)
- **I7 the footer is a selection over facts.** The App computes the facts and the
  bar places the segments; a segment never decides what a chip means, and the
  footer stays one row. (M007)

### Capabilities

- `/models` shows each model's reasoning levels on the model's own row and lets
  the user pick one with `h`/`l` and the arrow keys. (M001)
- `/edit` and `/tool` become the parents of their families. (M003)
- `/tasks` gains the delete action. (M003)
- `/agents` becomes the place to edit, add, scope, disable, restore and delete
  agents and subagents. (M004)
- `/advisor` can be turned on and off per checkout, and its model chosen from the
  shared picker. (M005)
- `/themes` is a plain filterable list: one row per theme, no colour code, and
  stepping that wraps at both ends. (M006)
- `/statusline` lets a user add, remove and reorder the bottom line's elements,
  saved globally and rendered in compact labels. (M007)

### Infrastructure

- A `worktree_preference` store with a revision (ADR-0079).
- A `DocumentScope::ProjectAgent` root with its own gate (ADR-0078).
- `ModelDialog` gains a selection target. (M005)
- `components/list_filter.rs`: one bounded filter grammar and filter row, shared
  by the panel lists and the theme picker. (M006)
- `components/status_segments.rs` and the `statusline.segments` preference: one
  table of footer elements and one global selection over it. (M007)

### Polish

- The filter line's badge stops moving, and its typed text is themed. (M001)
- Content-derived dialog height replaces the 60×50 default where a box has few
  rows. (M002)
- The status line's labels lose their redundant prefixes: `build`, not
  `agent:build`; `minimal`, not `reasoning:minimal`. (M007)

## 3. Non-goals

- Implementing any ADR in this line. The two ADRs are `proposed`; a milestone
  that depends on one does not hand off until it is accepted.
- Reworking the `/worktree` picker's behaviour or the project picker's. Both are
  painted by `App` rather than by a widget; M002 makes their **frame**
  conformant and leaves their rows, keys and lifecycle alone.
- A plugin-contributed command surface (deferred by ADR-0052).
- Removing `/plan`, even though it shares `/tests`' permanently-empty state
  source. Not requested, and it is a product question of its own.
- Making the desktop renderer adopt the dialog frame. It has its own conformance
  gate and its own roadmap.
- A user-authored status line — a template string or a line drawn by an external
  process. Codex gates an equivalent behind an experimental flag; this line
  configures a fixed element set and creates no scripting surface.
- Changing the footer's height. `footer_height` stays 1; a selection is not a
  request for more rows.
- Compacting the status bar's **facts** — only its labels compact. A fact that
  needs a new round-trip is a new requirement, not a display option.

## 4. Current state (repository evidence)

- **Boxes do not share a frame in practice.** `Section` is the one producer of
  dialog chrome and paints the hint on the bottom edge
  (`crates/codegg-tui/src/components/section.rs:1`, `:130-218`), and
  `architecture/tui.md` states the outer frame always comes from `Section`
  (around the One dialog frame section). No modal calls `.hint(`; only
  `dialogs/plan.rs` and a middle box in `dialogs/question.rs` do. Every modal
  appends its verbs as an ordinary body line, after a blank spacer —
  `dialogs/model.rs:1527-1528`, `dialogs/agent.rs:219`, `dialogs/mcp.rs:275`,
  `dialogs/theme.rs`. The two pickers the owner pointed at are hand-rolled
  `Block`s: `commands/worktree_picker.rs:501` and
  `app/render.rs::render_project_picker`, both using `theme.border` rather than
  the focus policy.
- **`/agent` and `/agents` open the same box.** `commands/agents.rs:850-854`
  routes bare `/agents` to `Dialog::Agent`, which is the selector
  (`app/modal.rs:342-350`, `components/dialogs/agent.rs:183-207`). The catalog
  spells them as two identities, `agents` and `agent_select`
  (`crates/codegg-core/src/command_catalog.rs:968`, `:1022`).
- **The management surface already exists** as the Agents side panel
  (`/panels` → Agents): `e`/Enter edit, `n` new, `d` then `d` confirm delete,
  `t` deactivate, `r` restore (`crates/codegg-tui/src/panels/agents.rs:240-329`,
  `crates/codegg-tui/src/commands/agent_editor.rs:466-543`). It edits through the
  shared `document.v1` controller, not a form. It lists `registry.list()`, so it
  includes resolved subagents.
- **A disabled default disappears.** `src/agent/registry.rs:381-393` does
  `resolved.remove(&name)` on `disable = true`, so no surface can list or
  re-enable it.
- **`/models` never shows a reasoning ladder.** `ModelDialog::ladder` maps an
  absent capability to `Vec::new()` (`components/dialogs/model.rs:175-183`), while
  `reasoning_options(None)` already defines the known-label fallback
  (`crates/codegg-protocol/src/provider.rs:386`). `ladder_spans` paints an
  em-dash for an empty ladder (`:248-282`). The capability map is filled only
  from `SessionSelectionLoad` (`runtime/command_dispatch.rs:1475-1495`), so a box
  opened before that response has no entries. The keys are already wired: `h`/`l`
  and Left/Right call `cycle_level` (`:1249-1263`). The filter's typed text is
  `Span::raw` and the `NOR`/`INS` badge is appended directly after it
  (`:1438-1440`).
- **`/thinking` is not dead, but it looks dead.** It toggles
  `ui_state.show_thinking` (`commands/transcript.rs:26`) which gates rendering of
  **expanded** reasoning bodies (`components/messages.rs:2381`, `:2395`); every
  reasoning block starts collapsed (`:940`), so toggling changes nothing until a
  block is expanded.
- **`/tests` reads state that is permanently empty.** `TuiSessionState::from_events`
  has no production caller, so the test state is always `Unknown` (recorded at
  `plans/registry.md`, M007-H's four confirmed defects). `/tests` and `/test` are
  not the same command: `/test` runs a supervised suite.
- **`/task-del` and `/tasks` address different objects.** `/task-del <id>` sends
  `TuiCommand::DeleteTask` (`commands/tasks.rs:783-793`); the `/tasks` box's rows
  are `TaskViewRow { work_order, occurrence }`
  (`app/state/work_orders.rs:580-583`) and its `x` cancels rather than deletes
  (`components/dialogs/task_view.rs:328-331`).
- **`/advisor` cannot be changed.** One bare daemon-effect form; the arm maps an
  empty argument to a status read and anything else to `UnreadableArgument`
  (`src/core/daemon_commands.rs:234-248`, `:2143-2201`). Off is the absence of
  `advisor.model` in config, so off-by-default is already true.
- **The `/themes` box paints a colour code and five filled chips per theme.**
  `push_theme_row` is two rows, the second five `render_color_swatch` spans of
  `format!(" {} ", hex)` (`crates/codegg-tui/src/components/dialogs/theme.rs:353-397`).
  Both render paths budget `2 + (selected ? 1 : 0)` rows per theme against
  `area.height - 6` (`:161-176`, `:256`, `:416`) while the body is rendered with
  `Wrap { trim: true }` (`:284`, `:290`, `:440`), so a wrapped chip row is a
  visual row the budget cannot see; at an inner height of 6 the budget yields
  zero themes and the box paints an empty body.
- **The `/themes` box has no filter and clamps at both ends.** The file has no
  query field and no `InputMode`; `select_up`/`select_down` move only while
  `0 < selected < len - 1` (`:178-204`). 50 bundled themes therefore scroll one
  keystroke at a time. `ScrollPolicy::Wrap` exists
  (`components/scroll.rs:99-100`) and has no production caller — recorded in
  `plans/closure/tui-modularity-and-render-invariants/009-status.md:442`.
- **The theme picker has a second render path nothing calls.**
  `impl Widget for &ThemePickerDialog` (`:399-448`) re-implements the row loop and
  adds a `" Select Theme "` body row the live path never paints; every call site
  renders it as a `Component` (`app/modal.rs:388-398`).
- **The footer owns its own labels.** `StatusBarWidget`
  (`components/status_bar.rs:1-320`) holds thirteen fact fields and a label map
  (`:180-198`), and `apply_summary` recovers typed fields by splitting the chip
  strings on `subagents:`/`goal:`/`lsp:` (`:131-160`). The producer pushes the
  verbose forms: `agent:{name}` (`app/render.rs:3183`), `reasoning:{detail}`
  (`:3194`), `tasks:{n}` (`:3242`), `mem:{n}` (`:3237`), `shell:{n}` (`:3246`).
- **No status-line selection exists.** Nothing reads or writes one; the store's
  only footer keys are `theme.active` and `model.last_used`
  (`crates/codegg-core/src/storage/preferences.rs:14`, `:18`).
- **Three facts the footer could show are already cached.**
  `agent_state.current_model` (`app/state/agent.rs:16`),
  `session_state.git_sidebar` (`app/state/session.rs:174`), and
  `estimate_cost` (`app/mod.rs:14180`).

## 5. Target state

- Every modal: a `Section` edge, a Title-Cased title, the hint on the bottom
  edge, and a height derived from its content. The two `App`-painted pickers keep
  their rows and adopt the same edge.
- One `/agents`, which manages. One `/edit` with three forms. One `/tool` with
  two. One `/tasks`, with delete on the row. `/test` alone. No `/thinking`.
- `/advisor` bare opens the model picker; `/advisor on|off` sets the checkout's
  state; `/advisor model <m>` is what the picker dispatches.
- `/models` shows the ladder the capability publishes, the known-label fallback
  when it publishes none, and a filter line whose badge does not move.
- `/themes` is one row per theme with no colour of its own, a shared filter line,
  and stepping that wraps while paging clamps.
- `/statusline` opens a box over a fixed element set: pinned `status` and the undo
  notice, the rest ticked or unticked and reordered within their slot, saved in
  `user_preferences` and rendered in compact labels by a bar that knows no facts.

## 6. Dependency graph

| Edge | Kind | Reason |
|---|---|---|
| M001 → M002 | interface | both edit `components/dialogs/model.rs`; M002 moves the hint M001 must leave in place. Serialise. |
| M002 → M004 | soft | the `/agents` box adopts the frame M002 defines. |
| M002 → M005 | soft | the picker in advisor-target mode is a M002-conformant box. |
| M003 ↔ M005 | operational | both bump the catalog `version` and both edit `docs/command-retirements.toml`; one bump covers both if they land together. |
| M004 → ADR-0078 | hard | no management surface for disabled defaults until the identity rule is accepted. |
| M005 → ADR-0079 | hard | no per-checkout state until the scope rule is accepted. |
| M003 → M004 | interface | M003 retires `/agent` and leaves bare `/agents` as the only entry point, so M004 re-routes that one form and adds none. |
| M001 → M006 | interface | both rewrite a filter line: M001 themes `/models`' typed text and pins its badge, M006 extracts the shared row. Serialise. |
| M002 → M006 | soft | the picker's verbs move to `Section::hint`, the shape M002 defines and its guard enforces. |
| M006 → M007 | interface | `/statusline`'s box reuses `components/list_filter.rs`; the extraction must land first or the box is a third copy. |
| M003 ↔ M007 | operational | both bump the catalog `version` (M003 to its consolidation, M007 to 19) and both change the top-level count; one bump covers both if they land together. |
| M005 ↔ M007 | operational | both bump the catalog `version`; must not be in flight together. |

## 7. Milestones

### M001 — the `/models` dialog tells the truth

Class: capability. Plan: `001-models-picker-reasoning-and-filter.md`.

Restore the reasoning ladder by honouring the fallback `reasoning_options`
already defines, supply the capability map when the box opens rather than only
after a session-selection load, pin the mode badge so it cannot move, theme the
typed filter, and move the verbs from a body line to the frame hint.

### M002 — one dialog frame

Class: invariant + polish. Plan: `002-one-dialog-frame.md`.

Make `Section` + `Section::hint` + a content-derived height the only shape a
modal may take, adopt it in every dialog, convert the two `App`-painted pickers
to the same edge without touching their rows, and add a guard that fails when a
modal appends its verbs as a body line.

### M003 — command consolidation

Class: capability. Plan: `003-command-consolidation.md`.

Create `/edit` and `/tool` as **placeholders**: the bare form is a usage arm that
performs no effect, and only the verbs do work (D1, D2). Retire `/agent`,
`/tests`, `/thinking`, `/task`, `/task-del` and the five hyphenated names, and
retire the plumbing `/task-del` alone produced. Nothing moves into the `/tasks`
box (D6). Update the retirement manifest, the hyphen allowlist, the TUI command
table and every test and doc that names a retired spelling.

### M004 — `/agents` manages agents and subagents

Class: capability. Plan: `004-agents-management-surface.md`.

Bare `/agents` opens management, not selection. The panel lists subagents and
disabled defaults, offers `e` edit through the existing document editor with a
complete new-agent template, `a` add with a scope question defaulting to project,
`s` scope move, `r` restore a default, and `d` delete-or-disable with
confirmation. Depends on ADR-0078 (**accepted** 2026-12-02).

### M005 — `/advisor` per checkout

Class: capability. Plan: `005-advisor-per-checkout.md`.

`/advisor on|off|model` as daemon-effect forms, a `worktree_preference` store,
and bare `/advisor` opening the shared picker in an advisor-target mode. Depends
on ADR-0079 (**accepted** 2026-12-02).

### M006 — the `/themes` box is a list

Class: polish + invariant. Plan: `006-themes-box-canonicalization.md`.

One row per theme with no colour code and no filled chips; the row budget
computed once from the inner height; stepping wraps at both ends while paging
clamps; a bounded filter line shared with the panel lists through a new
`components/list_filter.rs`; the verbs on the frame's bottom edge; and the
uncalled `Widget` render path deleted. The colour guard loses its last
exemption for this file, which does not detect itself.

### M007 — `/statusline`

Class: capability. Plan: `007-statusline-command.md`.

A new `/statusline` frontend-effect command opens a box over a fixed element
set. `StatusFacts` replaces the string-carrying summary, `components/status_segments.rs`
owns the ids, slots, compact labels and defaults, and the bar places segments
without knowing what any of them means. The selection is a bounded
comma-separated value in `user_preferences` under `statusline.segments`, written
like the theme and read once at startup. `status` and the undo notice are
pinned; `reasoning` is selectable and on by default (D9).

## 8. Cross-cutting requirements

- **Catalogue first.** A command change edits `crates/codegg-core/src/command_catalog.rs`
  before anything else, and the TUI table follows in the same commit.
- **Guards in the same commit.** `docs/command-retirements.toml`,
  `docs/command-hyphen-allowlist.toml`,
  `plans/implementation/command-hierarchy-and-completion/005-top-level-budget.md`
  and the census the guard reads must agree after every milestone that changes
  the command set.
- **The comment budget is a ceiling.** Each plan names the files whose comments it
  adds to; `python3 scripts/check_comment_budget.py --bank` is the documented
  response to an overrun, never a blanket raise.
- **Themes.** No literal colour. `scripts/check_no_hardcoded_selection_colours.py`
  must stay green.
- **No `#[ignore]`, no `#[allow(dead_code)]`, no weakened assertion.**
- **A guard change is a recorded extension, never a removal.** M007 adds a check
  to `scripts/check_tui_reasoning_surface.py` and does not relax one; M006 removes
  a stale entry from `check_no_hardcoded_selection_colours.py`'s allowlist, which
  that guard cannot detect for itself.

## 9. Verification strategy

Per milestone: the focused suites, then `scripts/verify.sh quick`, then clippy on
the touched crates with `-D warnings`. M001 and M002 add render assertions on the
text buffer, not on helper return values. M003 adds the guard runs the catalogue
guard already performs plus a test that every retired spelling fails to resolve.
M004 and M005 add a projection test per consumer and a scope test per store.

### 9.1 Line-level verification findings

`scripts/verify.sh full` is the line's gate: the guard phase, clippy with
`-D warnings`, the trusted sandbox-helper build, the whole-workspace nextest
sweep under the `ci` profile and the bounded feature pass. The gate exited
**100**. The whole-workspace sweep — the one that covers `codegg-tui`,
`codegg-core` and `codegg-config` — ran **18294 tests: 18294 passed, 0
failed, 12 skipped**. The bounded feature pass, re-run to completion because
nextest stops at the first failure, ran **5503 tests: 5497 passed, 6 failed,
5 skipped**.

The sweeps reach past the line's own surface, so they name four findings that
are **not** this line's to fix. They are recorded here rather than folded in,
and each is classified with the evidence that settles it. The measured counts
and the raw logs are in
[`closure/command-surface-and-dialog-management-corrective/receipts/verification-evidence.md`](closure/command-surface-and-dialog-management-corrective/receipts/verification-evidence.md).

| severity | finding | evidence | disposition |
|---|---|---|---|
| medium | `codegg-client::gui_client child_exit_before_readiness_returns_a_typed_startup_error` | At the baseline `0dd6274e0`, in a detached worktree with its own target directory: 9 tests run, 8 passed, 1 failed — this test. In this tree: 12 of 12 consecutive repeat runs passed with the variant the fixture wants (`ChildExited("exit status exit status: 17")`), and the test passed in the final whole-workspace sweep. `crates/codegg-client` carries no diff in this line. | **Pre-existing and flaky.** It belongs to the `codegg-client` line. Not folded in, and no production code in `crates/codegg-client` is touched. |
| medium | `codegg::lsp_test_support lsp_completion_trajectory` — six tests | The baseline `0dd6274e0`, in a detached worktree with its own target directory, runs the same filter and reproduces the **identical six** (12 tests run: 6 passed, 6 failed). This tree's feature pass re-run to completion: 5503 tests run, 5497 passed, 6 failed, 5 skipped — the same six. The target is `required-features = ["lsp-test-support"]` (`Cargo.toml:408`) and CI runs only the workspace sweep without that feature, so **CI never builds it**. `git diff 0dd6274e0 -- crates/egglsp/ crates/egglsp-test-server/ src/core/daemon_lsp.rs src/core/daemon_lsp_completion.rs tests/lsp_test_support/` is empty. | **Pre-existing and local-only.** The line's own gate — the `ci` sweep — is green. The residual is named rather than folded in, and the exit code is reported as it is. |
| medium | `tui_render::nested_runtime_command_dispatch::worktree_command_routes_without_waiting_on_a_runtime_handle` asserted the retired `/worktree` deep link | The deep link was removed by `0c247005d` under an owner decision on the worktree-picker line; the fixture was never updated and fails identically at the baseline, verbatim: `panicked at crates/codegg-tui/tests/tui_render/nested_runtime_command_dispatch.inc:156:9: /worktree must open the Workspace dashboard`, `test result: FAILED. 0 passed; 1 failed`. `git diff 0dd6274e0 -- crates/codegg-tui/src/app/mod.rs` names no `worktree`, and the only diff in `crates/codegg-tui/src/commands/worktree_picker.rs` is this line's M002 dialog-frame conversion inside `render` — its `dispatch` is untouched. | **A stale assertion, repaired out of scope.** The fixture now asserts the **current** contract — bare `/worktree` opens its own picker, the Workspace dashboard is absent, the route is not `Route::Workspace`, the list read is issued as a task, no toast, command mode exited — which is six assertions against the two it had. The repair is recorded here because the line's own sweep found it; the contract it repairs belongs to the worktree-picker line. |
| high | `/worktree <name>` typed at the prompt never reaches the switch path | `App::slash_candidate_nodes`'s miss branch (`crates/codegg-tui/src/app/mod.rs:9540-9545`) keeps "the last valid menu visible", so `handle_slash_enter` (`:9631`) completes the highlighted `new` child, `complete_slash_candidate` (`:9601-9629`) rewrites the typed line to `/worktree new`, and the create form runs. Observed directly: the prompt reads `/worktree no-such-worktree` before Enter; after Enter the prompt is cleared, `command_mode` is false, `dialog` is `None`, no toast is raised and `pending_selector` is `None`. The completion path carries no diff in this line. | **Pre-existing and out of scope.** The argument-source contract belongs to the worktree-picker line and ADR-0077. This line neither fixes it nor enshrines it — the repaired fixture drives **bare** `/worktree`, not the typed-name path. |

One finding **is** this line's own: the catalog's level-zero count assertion
was left at `81` when the catalog holds **82** identities (`89` at the
baseline, less the ten identities M003 retired, plus the two parents it added
and `/statusline` — `89 - 10 + 3 = 82`). It is corrected in
`crates/codegg-core/src/command_tree.rs`, with the arithmetic in the comment
beside the assertion so the count moves with the catalog.

## 10. Risks and decision points

**Risks.**

- M002 touches every dialog, which is the largest blast radius in the line. Its
  guard is what keeps it from regressing one dialog at a time.
- M003 retires ten names. A spelling missed in `tests/` or a doc fails the
  catalogue guard, not the compiler.
- M004 changes the meaning of `AgentRegistry::list()`. Every consumer must be
  classified in the same commit.
- M005 changes the kind of the bare `/advisor` form, which the catalog allows but
  which a frontend that assumed a daemon effect will notice at runtime.

**Decisions.** D1–D6 were answered by the owner on 2026-12-01, and D8 on the same
day, and D9 on 2026-12-02. **D7 is the only gate still open**, and it is a width
question rather than a design one. An implementer may not re-open a decided gate
and may not settle D7 silently.

- **D1 — bare `/edit`. DECIDED: a placeholder.** It performs no effect for now,
  so typing `/edit` prints the parent's forms — `undo`, `reapply`, `checkpoints` —
  and changes nothing. The earlier recommendation (list the checkpoints) is **not**
  adopted.
- **D2 — bare `/tool`. DECIDED: a placeholder.** Same shape as D1: a usage arm
  naming `backends` and `contracts`, and no summary box. The earlier
  recommendation (one combined box) is **not** adopted.
- **D3 — `/thinking`. DECIDED: remove it**, on the owner's ground that
  `/reasoning` already covers it. The command and `ui_state.show_thinking` go
  together, so expanded reasoning bodies always render and per-block disclosure
  plus `/expand-all` are the only controls. The record keeps the mechanism
  straight: the toggle does work, but it gates **expanded** bodies
  (`components/messages.rs:2381`, `:2395`) while every block starts collapsed
  (`:940`) — right in effect, wrong in cause.
- **D4 — `/tests`. DECIDED: delete it, with no replacement**, on the owner's
  ground that `/test` covers the need and duplicates are unwanted. The plan must
  not restate that as a finding: `/tests` is not the same command as `/test`, and
  its source is permanently empty (`TuiSessionState::from_events` has no
  production caller), so the deletion removes an empty box rather than a
  capability. `/test` is untouched.
- **D5 — `/agents`. DECIDED: it manages and does not select.** The selector
  dialog goes with `/agent` (M003), and `TuiMsg::SelectAgent` goes with the
  dialog because that dialog is its only producer
  (`components/dialogs/agent.rs:272`; the variant is `app/types.rs:199`, handled
  at `app/input.rs:119`). Switching survives: `Ctrl+A` is `SwitchAgent`
  (`input.rs:14`, `:966`), asserted in both the Insert and Normal maps. No
  separate picker is added.
- **D6 — what `/tasks` deletes. DECIDED: nothing new.** The owner read the gate
  as old terminology and named the intent as *stop or drop tasks manually*, which
  the box already serves: `x` cancels a waiting row and `/stop` stops a running
  turn. No `d` key is added and `/task-del` retires rather than moving. **This is
  a decided capability removal and the record must not soften it:** `/task-del` is
  the only producer of `TuiCommand::DeleteTask` (`commands/tasks.rs:791`), which
  resolves an id and sends the daemon command `task_del` (`:367`), answered with
  `CoreResponse::ScheduleDeleted` (`src/core/daemon.rs:5761`). Nothing else
  reaches it — the TUI's one other `ScheduleDeleted` mention is an exhaustive
  match arm in a test-only helper (`commands/sessions.rs:2006`). After M003 a
  durable schedule can no longer be deleted from any surface, and M003 §14
  records that outcome instead of claiming no capability was lost.
- **D7 — the `/models` width. OPEN.** `ModelDialog` does not override
  `Component::preferred_area`, so the box is drawn at 60% of the frame width
  (`components/component.rs:286-288`, clamped by
  `components/dialog_size.rs:21-35`, which is a no-op at 60%). The receipt showed
  a box close to the full frame width, which the source does not explain. Until
  the owner says which width is wanted, **M002 changes no dialog's width**.
- **D8 — where the hint sits. DECIDED by the owner on 2026-12-01: the bottom
  border.** `Section::hint` paints `title_bottom`, and it is the one primitive with
  the one test that already asserts the placement; no footer-row helper is added.
  The accepted visible cost is that the `/worktree` footer moves down one row, from
  the last inner row to the border, and every other modal's verbs follow it. M002's
  §16 records the decision so an implementer does not re-litigate it.
- **D9 — may `/statusline` hide the `reasoning` element? DECIDED by the owner on
  2026-12-02: yes, and it is on by default.** The recommendation (keep it pinned)
  is **not** adopted. The consequence is a contract change, not a configuration
  one, and the record keeps the two apart: `architecture/tui.md`'s sentence that
  the indicator is unconditional content is amended to say the **fact** is
  produced unconditionally while its **visibility** is a user preference, and
  `scripts/check_tui_reasoning_surface.py` is **extended** — never relaxed — so
  the omission may come only from the selection and never from the reasoning
  state. Both halves stay checkable: the producer still pushes the chip with no
  condition on the selection, and no module that composes the footer may branch
  on the selection's value to omit it. The space argument did not carry the
  decision (the compact form is four to seven columns); the owner's ground is
  that a footer element the user cannot remove is an exception they did not ask
  for, and `/statusline`'s premise is that the line is theirs.

## 11. Completion definition

The line is closed when: every modal draws its edge, title and hint through
`Section` and a guard proves a body-line hint cannot return; the command set has
one `/agents`, one `/edit`, one `/tool`, one `/tasks`, one `/test`, and no
`/thinking`, with every retired spelling recorded and unresolvable; `/models`
shows a ladder for every model, the fallback included, with a badge that does not
move; `/agents` manages agents and subagents including disabled defaults and
scope moves; `/advisor` can be toggled per checkout with its model chosen
from the shared picker; `/themes` is a one-row-per-theme list with a shared
filter line and wrapping steps; and `/statusline` persists a selection over a
fixed element set with compact labels and a bar that holds no facts.

## 12. Milestone status table

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| M001 | closed | `implementation/command-surface-and-dialog-management-corrective/001-models-picker-reasoning-and-filter.md` | closure/command-surface-and-dialog-management-corrective/001-models-picker-reasoning-and-filter-status.md | none |
| M002 | closed | `implementation/command-surface-and-dialog-management-corrective/002-one-dialog-frame.md` | closure/command-surface-and-dialog-management-corrective/002-one-dialog-frame-status.md | after M001; **D7 open** — no width change |
| M003 | closed | `implementation/command-surface-and-dialog-management-corrective/003-command-consolidation.md` | closure/command-surface-and-dialog-management-corrective/003-command-consolidation-status.md | none — D1, D2, D3, D4 and D6 decided 2026-12-01 |
| M004 | closed | `implementation/command-surface-and-dialog-management-corrective/004-agents-management-surface.md` | closure/command-surface-and-dialog-management-corrective/004-agents-management-surface-status.md | ADR-0078 **accepted** 2026-12-02 (D5 decided 2026-12-01) |
| M005 | closed | `implementation/command-surface-and-dialog-management-corrective/005-advisor-per-checkout.md` | closure/command-surface-and-dialog-management-corrective/005-advisor-per-checkout-status.md | ADR-0079 **accepted** 2026-12-02; §15's cross-checkout restart receipt was not produced — record §3 |
| M006 | closed | `implementation/command-surface-and-dialog-management-corrective/006-themes-box-canonicalization.md` | closure/command-surface-and-dialog-management-corrective/006-themes-box-canonicalization-status.md | after M001 and M002 (soft); no open decision |
| M007 | closed | `implementation/command-surface-and-dialog-management-corrective/007-statusline-command.md` | closure/command-surface-and-dialog-management-corrective/007-statusline-command-status.md | after M006; D9 decided 2026-12-02 (`reasoning` selectable, on by default); must not be in flight with M003 or M005 (catalog version) |
