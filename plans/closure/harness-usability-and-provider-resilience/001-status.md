# Harness Usability and Provider Resilience Milestone 001 — Closure Status

Status: closed 2026-12-15

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/001-session-panel-sections.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

## 1. Outcome

The Session panel's six primary sections — Todos, Subagents, Jobs, MCP servers, Skills and
Snippets — now share one collapsible header and row interaction contract. The default
`SessionPanelSelection` order is Todos, Subagents, Jobs, MCP, Skills, Snippets, and paint,
hit-target and keyboard focus traversal all follow that same selection order. MCP, Skills and
Snippets gained collapse state and focusable headers; their rows use the same highlight styling
and keep their existing activation paths (MCP rows open the `/mcps` dialog through the new
`TuiMsg::OpenMcpDialog`, Skills activate the named skill, Snippets insert their title). Focus
navigation wraps at the first and last target and reconciles when a focused section is removed.

The Agent Runs section was removed from the Session panel: its data types, fields, setters,
helpers, paint block, hit targets, focus targets, activation variants and tests are gone, and
`agent-runs` is no longer a registered section ID or part of the default selection. The
projection's `agent_runs`/`run_groups`/`agent_tree` data and other consumers are unchanged.

## 2. Work-package evidence

| WP | Change | Source | Tests |
|---|---|---|---|
| A — single ordered section model | Focus traversal iterates `SessionPanelSelection`; paint and hit targets share `order_sidebar_rows`; Agent Runs removed | `crates/codegg-tui/src/components/sidebar.rs`, `crates/codegg-tui/src/components/session_sections.rs`, `crates/codegg-tui/src/app/render.rs`, `crates/codegg-tui/src/app/mod.rs`, `crates/codegg-tui/src/app/input.rs`, `crates/codegg-tui/src/app/types.rs`, `crates/codegg-tui/src/panels/session.rs` | `focus_and_paint_agree_on_the_six_section_order`, `focus_navigation_wraps_and_reconciles_when_a_section_is_removed`, `parser_has_distinct_panel_vocabulary`, `selected_empty_sections_keep_headers_without_rows` |
| B — collapsible unified MCP/Skills/Snippets | Collapse fields and toggle arms for MCP/Skills/Snippets; unified header/row rendering; row activation routing | `crates/codegg-tui/src/components/sidebar.rs`, `crates/codegg-tui/src/panels/session.rs`, `crates/codegg-tui/src/app/input.rs` | `every_selected_section_collapses_and_expands_even_when_empty`, `collapsing_a_populated_section_hides_its_rows_but_keeps_its_header`, `mcp_and_snippet_rows_keep_their_activation_actions`, `skill_rows_are_focusable_and_activate_the_named_skill` |
| Docs | Sessions-panel section order, collapse contract, activation, navigation wrap and Agent Runs removal | `architecture/tui.md`, `docs/tui.md` | Dated Source verification entries added 2026-12-15 |

## 3. Verification

- `cargo test -p codegg-tui --lib -- sidebar`: 53 passed, 0 failed.
- `cargo test -p codegg-tui --lib -- session_sections`: 9 passed, 0 failed.
- `cargo test -p codegg-tui --test tui_render -- tui_render`: 125 passed, 0 failed.
- `cargo test -p codegg-tui --test tui_render -- session_panel_sections`: 10 passed, 0 failed.
- `python3 scripts/check_tui_render_cost.py`: passed.
- `python3 scripts/check_tui_subagent_name_pool_isolation.py`: passed.
- `scripts/verify.sh quick`: all guards passed after the comment-budget trim/re-bank and test
  portfolio consolidation (recorded in the plan commit).

## 4. Residual evidence

No live `tui-test` frame capture was taken specifically for this milestone; rendered-frame
coverage comes from the sidebar unit tests and the `tui_render` family. Live UI acceptance is
recorded under plan 009.
