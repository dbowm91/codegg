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
| WP E / §13.6: Enter narrows parents, runs leaves, resolves a unique partial match, leaves an ambiguous match open, and reports required arguments | **met** | handle_slash_enter/finish_slash_resolution implement these cases; completion_enter_narrows_parents_runs_leaves_and_reports_required_arguments tests them. |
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

## 6. Open question for the owner: a parent's own bare form

Found while closing out the tui_render family (2026-11-29). **Not a defect claim — a decision
that has not been taken, recorded so it is not lost.**

The popup rule M002 owns is "Enter on a parent completes and narrows; Enter on a leaf runs". The
catalog uses the **empty form** to mark a command that is both a command and a parent: eleven
commands declare an empty form *and* child forms (`/skill`, `/agents`, `/memory`, `/habit`,
`/research`, `/review`, `/security_review`, `/terminal`, `/plugin`, `/collaborators`, `/chat`),
while `/lsp` declares no empty form and is therefore a pure parent. Under the popup rule, the
bare spelling of those eleven narrows to the child menu and never runs the empty form, so:

- `FrontendAction::OpenAgentsDialog` declares the form `("agents", "")`
  (crates/codegg-core/src/frontend_action.rs:249-257) and `dispatch_agents` opens `Dialog::Agent`
  for an empty argument (crates/codegg-tui/src/commands/agents.rs:761-763) — but the typed
  spelling never reaches it. `TuiMsg::OpenAgentDialog` has no producer
  (crates/codegg-tui/src/app/types.rs:170 declares it, crates/codegg-tui/src/app/input.rs:19
  handles it, nothing sends it), and `/agent` bare is refused by `argument_required: true` on the
  `agent_select` empty form, so the agent editor has no typed route at all.
- Seven of the eleven have a **served daemon effect row** for the empty form — `("memory","")`,
  `("habit","")`, `("research","")`, `("review","")`, `("security_review","")`,
  `("collaborators","")` and `("plugin","")` — so those rows are reachable from the daemon
  and from the desktop, but not from the TUI composer.
- The shared resolver disagrees with the popup: `codegg_core::command_tree::resolve` answers a
  bare parent that declares a form with `Resolution::Exact` for that form, and reserves
  `Resolution::Prefix` for a trailing space
  (crates/codegg-core/src/command_tree.rs:281-298). The M002 plan's own deliverable sentence
  says "a space lists that command's children".

**Disposition taken here:** the plan's WP E and its acceptance test
(`completion_enter_narrows_parents_runs_leaves_and_reports_required_arguments`) are the design
authority for this surface, so the product was left alone and the stale integration test
(`bare_agents_opens_the_agent_dialog`) was rewritten to the designed behaviour — Enter on bare
`/agents` completes the level, narrows to the children and opens no dialog. The alternative
reading — that the popup should mirror the resolver and run the parent's own form when the
spelling has no trailing space — would change the bare behaviour of all eleven commands and
would break that acceptance test, which is a product decision rather than a closeout fix.

**What the owner has to decide:** whether a parent that declares its own empty form is runnable by
its bare spelling. If it is, the popup rule needs to distinguish "declares a form of its own" from
"pure parent" (the tree already carries that fact in `Node::declared_form`, which is private to
`codegg-core`), and the eleven bare forms become reachable again. If it is not, the empty forms of
those eleven commands are declarations with no typed route, and the catalog and the frontend action
declarations should stop claiming them.
