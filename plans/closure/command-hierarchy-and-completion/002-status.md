# Command Hierarchy M002 — Level-Aware Completion: closure record

Status: **conditionally closed** — the implementation landed and the evidence collected here is local; hosted CI has never run for this worktree, and a local gate is not hosted qualification.
Base: plan baseline 77f32ebe; implementing commit's immediate parent a8760fd27db687c61af34c64365c4ed21fb0c816
Plan: plans/implementation/command-hierarchy-and-completion/002-level-aware-completion.md
Implementing commit: 86db334c3

## 1. Result and historical baseline

M002 replaced the flat slash-name source with a tree-derived completion level, a single
row list, wrap-around navigation, Tab completion, Enter parent/leaf handling, and a
breadcrumb renderer. At the plan baseline 77f32ebe, the catalog had **159 identities,
165 forms, version 4**; after M001 and at M002's implementing commit it still had **159
identities, 165 forms, version 5**. The M002 commit did not change command_catalog.rs.
The M002 plan did not predict a total identity count. Its baseline examples were five
children under /agents (--all, diff, reload, show, validate) and one under
/collaborators (presence); the M002 render tests contain those exact rows.

Catalog movement after M002 is not M002 evidence: by M003's own base
b77184a67 it was 108 identities / 147 forms, M003 (cda4090bb) made it 88 / 147,
and M004 (a4d83ca5b) kept 88 / 147 while adding space-bearing LSP form paths.

The five requested behaviors are located as follows: level derivation in App::slash_level
and row preparation in slash_candidate_nodes/completion_rows
(crates/codegg-tui/src/app/mod.rs:9406 and crates/codegg-tui/src/app/mod.rs:9556);
Tab dispatches to complete_slash_segment from the popup-only key branch
(crates/codegg-tui/src/app/mod.rs:4131, crates/codegg-tui/src/app/mod.rs:9618);
wrap-around is move_completion (crates/codegg-tui/src/app/mod.rs:9607);
alphabetical/prefix-first order is in slash_candidate_nodes and slash_segment_order
(crates/codegg-tui/src/app/mod.rs:768, crates/codegg-tui/src/app/mod.rs:9556); breadcrumb text is
supplied by slash_level and drawn by render_completions
(crates/codegg-tui/src/app/render.rs:3784).

## 2. Acceptance criteria

| Plan criterion | State | Reason / disposition |
|---|---|---|
| WP A / §13.1: /, /memory, /memory , /memory s, and /lsp preview derive their documented level; /agents and /collaborators have the baseline child menus | **partly met** | M002's tests check level fields for /, /memory, /memory , /memory s, and /agents show ; the historical render test checks the root plus the five /agents and one /collaborators rows. /memory children were explicitly deferred to M003. /lsp preview is not a valid M002-baseline path: the historical catalog had standalone /lsp-preview IDs, not an /lsp parent. M004 owns the later LSP grouping, whose actual forms include cache clear, not preview. |
| WP B / §13.2–3: child rows are alphabetical; prefix matches precede substring matches; a one-character segment narrows; bare / has only top-level rows | **met** | slash_candidate_nodes sorts prefix and substring matches alphabetically; the M002 unit and TestBackend render tests assert ordering and that / does not show the --all child. |
| WP C / §13.5: one movement helper wraps both ends and handles one row | **met** | move_completion uses modular arithmetic; completion_movement_wraps_at_both_ends_and_for_one_row covers both boundaries and a single row. |
| WP D / §13.4: Tab completes the highlighted segment, executes nothing, and is bound only for an open slash popup | **met** | The key branch checks show_completions and CompletionType::Slash before calling complete_slash_segment. The M002 test checks inserted text, no dispatch, and closed-popup behavior. |
| WP E / §13.6: Enter narrows parents, runs leaves, resolves a unique partial match, leaves an ambiguous match open, and reports required arguments | **met, and stated more precisely since** | handle_slash_enter/finish_slash_resolution implement these cases; completion_enter_narrows_parents_runs_leaves_and_reports_required_arguments tests them. §6 records the owner's 2026-11-30 decision that a node which declares a form of its own **runs** it, and only a node that merely groups children narrows — the test now names `/lsp` as the pure parent it narrows and `/agents` as the command that declares a form it runs. |
| WP F / §13.7: segment labels, form summary, breadcrumb, and required-argument hint render; popup remains at most eight rows with selection visible | **partly met** | completion_rows maps the segment and summary; render_completions renders the breadcrumb/hint and caps the height at eight while scrolling to the selection. TestBackend render tests cover the root/child breadcrumb and argument hint, but no non-empty summary assertion or local run of the render family was collected here. |
| §13.8 / closure evidence: recorded frames for criteria 1, 2, 4, and 5 | **partly met** | M002 added TestBackend buffer-render assertions for root/child menus and a Tab row-selection case. No wrap-specific recorded frame or interactive tui-test receipt is present in the implementation commit/evidence inspected. No later implementation milestone owns that missing M002 receipt. |

## 3. Local evidence collected

- git show --stat 86db334c3: TUI app, render, completion tests, render-family tests, and docs/tui.md; no catalog file.
- Historical catalog source: 159 identities / 165 forms / version 5 at M002; five /agents children and /collaborators presence. The same source has separate hyphenated LSP IDs, not /lsp preview.
- CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib completion at current HEAD: **test result: ok. 79 passed; 0 failed; 0 ignored; 0 measured; 3262 filtered out; finished in 10.07s**.
- The dependent core command-tree run at current HEAD: **test result: ok. 13 passed; 0 failed**. An earlier run observed a transient failure in level_zero_ordering_is_alphabetical_and_stable while that test was being edited concurrently; it passes on the settled tree and is not backdated to M002.

The tui_render family, tui-test receipt, scripts/verify.sh quick, and hosted CI were not run here.

## 4. What M002 did not do

- It did not alter the command catalog or wire protocol, merge/rename commands, or add a TUI-side path table.
- It did not change the desktop frontend.
- It did not implement the /memory child forms (M003) or the later two-token LSP paths (M004).
- It did not provide hosted CI qualification; the interactive receipt and wrap-specific recorded frame remain unconfirmed.

## 5. Plan/source discrepancies

- The plan's /lsp preview examples are not present at the M002 baseline: it had separate /lsp-preview command IDs; M004 later grouped LSP forms under /lsp but did not add a preview form.
- The plan calls the Tab method complete_segment; the implementation names it complete_slash_segment. The behavior is present.

## 6. A parent's own bare form (decided 2026-11-30)

**The owner's decision: the bare form of a parent that declares one is runnable.**

Found while closing out the tui_render family (2026-11-29) and decided by the owner on
2026-11-30. This section replaces the deferral it started as.

The catalog uses the **empty form** to mark a command that is both a command and a parent:
eleven commands declare an empty form *and* child forms (`/skill`, `/agents`, `/memory`,
`/habit`, `/research`, `/review`, `/security_review`, `/terminal`, `/plugin`, `/collaborators`,
`/chat`), while `/lsp` declares no empty form and is therefore a pure parent. The popup used to
treat "has children" as navigation, so the bare spelling of those eleven narrowed to the child
menu and never ran the empty form:

- `FrontendAction::OpenAgentsDialog` declares the form `("agents", "")`
  (crates/codegg-core/src/frontend_action.rs:249-257) and `dispatch_agents` opens `Dialog::Agent`
  for an empty argument (crates/codegg-tui/src/commands/agents.rs:761-763), so with the bare
  spelling narrowed the agent editor had no typed route at all — `TuiMsg::OpenAgentDialog` has
  no producer (crates/codegg-tui/src/app/types.rs:170 declares it,
  crates/codegg-tui/src/app/input.rs:19 handles it, nothing sends it), and `/agent` bare is
  refused by `argument_required: true` on the `agent_select` empty form.
- Seven of the eleven have a **served daemon effect row** for the empty form — `("memory","")`,
  `("habit","")`, `("research","")`, `("review","")`, `("security_review","")`,
  `("collaborators","")` and `("plugin","")` — so those rows were reachable from the daemon
  and from the desktop, but not from the TUI composer.
- The shared resolver already disagreed with the popup: `codegg_core::command_tree::resolve`
  answers a bare parent that declares a form with `Resolution::Exact` for that form, and reserves
  `Resolution::Prefix` for a trailing space
  (crates/codegg-core/src/command_tree.rs:281-298). The M002 plan's own deliverable sentence says
  "a space lists that command's children".

### 6.1 What changed

- `codegg_core::command_tree::Node` grew `declares_form()`, exposing the fact the resolver
  already reads rather than a second opinion. The distinction the popup needs is **not**
  `form.is_empty()`: a root node without an empty form (`/lsp`) also has an empty `form` string,
  and only `declared_form` separates the two.
- `handle_slash_enter` (crates/codegg-tui/src/app/mod.rs) now narrows only when the node has
  children **and** declares no form of its own. A node that declares one runs it.
- `complete_slash_candidate` takes `open_level`: the trailing space is what asks for the child
  menu, so a node being **run** must not gain one — `resolve` reads a trailing space as a
  request for the level and answers `Prefix`, which never dispatches. `Tab` still opens the
  level, so `/agents` + `Tab` is still `/agents `.

The child menu is now reached by the trailing space: `/agents ` lists `--all`, `show`, `diff`,
`validate` and `reload`, and the bare `/agents` opens the agents surface.

### 6.2 What the milestone's acceptance row now says

WP E (§13.6) reads "Enter narrows parents, runs leaves". The rule is unchanged for a pure
parent and is now explicit about the other kind: a node that declares a form of its own runs it,
and only a node that merely groups children narrows. The acceptance test
`completion_enter_narrows_parents_runs_leaves_and_reports_required_arguments` was rewritten to
say so — `/lsp` is the pure parent it narrows, `/agents` is the command that declares a form it
runs — and the `tui_render` family's `bare_agents_opens_the_agent_dialog` asserts the agent
dialog again.

`/agent`'s own empty form is **not** changed: it declares `argument_required: true`, and that is
a different question (a command that takes a name) rather than this one. The agents surface is
reachable from `/agents`.

### 6.3 The hosted run

The change landed as `45c1b865a`, and hosted CI run `46360207767` at that head reports **18001
tests run, 18001 passed** (1 leaky, 13 skipped), with clippy and every guard green — the same
18001 the previous green run `46353288206` reported at `4577b041f`, so the flip moved no test
and broke none. Local `scripts/verify.sh quick` is green at the same head.

### 6.4 The live frame

The frame was captured with the `tui-test` skill against `target/debug/codegg` running **its own**
daemon with `HOME=/tmp/cg-live2/home` and workspace `/tmp/cg-live2/ws` — an isolated environment
that cannot reach the owner's daemon or configuration, 120x40. The frames are
`/tmp/frames/agents-popup.{txt,svg}`, `/tmp/frames/agents-dialog.txt` with
`/tmp/frames/agents-bare-dialog.svg`, and `/tmp/frames/agents-children.{txt,svg}`; they sit
outside the repository as evidence for this record, not as checked-in fixtures. The isolated
daemon was stopped afterwards and the owner's daemon was never touched.

What they show, in the order the rule is read:

- `/a` lists eight root rows — `/agent`, `/agents`, `/approval`, `/chat`, `/collaborators`,
  `/compact`, `/edit-reapply`, `/expand-all` — so the popup does render candidate rows, and the
  single row a narrower filter leaves is the command itself rather than an empty menu.
- **Bare `/agents` opens the `Agents` dialog** — "Select Agent", listing `build`, `explore`,
  `general`, `plan`, `research` and `security-review`, with the footer "Esc close · ↑/↓ navigate
  · Enter select". The command ran on its bare spelling, which is the whole point of the
  owner's decision, and it is the route the agent editor had no typed spelling for at all.
- **`/agents ` (with the trailing space) opens the level instead**: the header reads `/agents ·
  ↑↓ navigate · Tab complete · Enter run/open · Esc cancel` over the five child forms `--all`,
  `diff`, `reload`, `show`, `validate`, alphabetically.

What they do not show: a child's result. The dialog lists the agents the isolated daemon knows,
and none of the five child forms is executed in the capture. That is the limit of a frame with
no session bound, not a claim about the children's behaviour.
