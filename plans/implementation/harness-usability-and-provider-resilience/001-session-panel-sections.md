# Harness Usability and Provider Resilience Milestone 001 — Session panel sections

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/001-status.md`

Repository baseline: `work/workorder2-20261215` at `7d6ecfe39`

Source roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#13-multi-project-and-multi-session-tui`
- `plans/000-long-term-specification.md#25-tui-target-behavior`

Applicable ADRs:

- None required.

Primary class: capability

## 1. Objective

Make every session-panel section collapsible, unified behind the Todos/Subagents/Jobs presentation
and interaction style, and ordered identically for painting and keyboard focus: Todos, Subagents,
Jobs, MCP servers, Skills, Snippets. Remove the Agent Runs section as a duplicate of Subagents.

## 2. Why this milestone is ready

The panel is a frontend-only surface over the existing session projection snapshot. The section
registry, collapse model and row components already exist for Todos/Subagents/Jobs, and the
sessions-panel/side-panel render test families cover the surface. No protocol, storage or
authorization dependency is required.

## 3. Current implementation evidence

- `crates/codegg-tui/src/components/sidebar.rs` `SidebarWidget::content_lines` paints Todos,
  Subagents, Jobs, MCP, Snippets, Skills; keyboard focus traversal follows a different order and
  includes Agent Runs plus other panel sections. `SidebarSection` and `toggle_section` provide
  collapse state only for the first implemented sections; MCP, Skills and Snippets render static
  headers.
- `crates/codegg-tui/src/components/session_sections.rs` registers MCP, Skills and Snippets with
  different row descriptors from Todos/Subagents/Jobs.
- Agent Runs consumes `snapshot.agent_runs`, `snapshot.run_groups` and the active/latest turn
  agent tree in `crates/codegg-tui/src/app/render.rs`; Subagents consumes the shared
  `SubagentRow` projection in the same renderer. The two overlap and duplicate delegated-run
  information.
- Focus and activation for section rows live in `sidebar.rs` and `app/mod.rs`; tests live in
  `crates/codegg-tui/tests/tui_render/session_panel.inc`,
  `tui_side_panels.inc` and `tui_main_buffer.inc`. Guards:
  `scripts/check_tui_subagent_name_pool_isolation.py` and
  `scripts/check_tui_render_cost.py`.

## 4. Invariants that must not regress

- Painted order and keyboard focus order are the same single-ordered list for the six sections.
- Agent Runs is not painted, focusable or selectable in the sessions panel; Subagents remains.
- Every section header toggles collapse/expand and collapsed state hides its rows while keeping the
  header selectable.
- MCP servers, Skills and Snippets keep their existing activation/open behavior; no action is
  dropped.
- Render cost and subagent-name isolation guards stay green.

## 5. Scope

### In scope

- Ordered six-section model shared by paint and focus: Todos, Subagents, Jobs, MCP servers,
  Skills, Snippets.
- Collapse state and unified header/row rendering for all six sections.
- Removal of the Agent Runs section from the sessions panel.

### Explicitly out of scope

- Removing `snapshot.agent_runs` or `run_groups` from the daemon projection or other surfaces.
- Changing subagent/job/MCP/skill/snippet data semantics or daemon requests.
- Redesigning unrelated sidebar sections (context, file changes, tool programs, convergences).

## 6. Required production changes

### Frontend or operator surface

- Introduce one ordered section list in the sidebar/session-section model consumed by both
  `content_lines` and focus traversal. Delete the Agent Runs paint/focus/activation branch from
  the sessions panel.
- Extend `SidebarSection` collapse handling to MCP servers, Skills and Snippets; give every
  section the same collapsible header affordance and row presentation contract as
  Todos/Subagents/Jobs (status/glyph/label layout, selection highlight, Enter/activation, collapse
  indicators).
- Route MCP/Skills/Snippets row activation through the existing sidebar action dispatch rather than
  separate static header handling. Normalize label truncation and omitted-count rows to the shared
  style.
- Keep other panel regions that focus traversal currently reaches after these six sections in
  their existing relative order.

### Documentation and static guards

- Update `architecture/tui.md` and `docs/tui.md` sessions-panel section list and collapse
  contract; re-check render tests and guards.

## 7. Ordered work packages

### Work package A — Single ordered section model

Intent: make paint and focus share one ordered list.

Required changes: define the six-section order; remove Agent Runs from panel sections; update
focus traversal and tests.

Acceptance evidence: a focus-order test matches rendered section headers exactly; Agent Runs absent.

### Work package B — Collapsible unified MCP, Skills and Snippets

Intent: bring the three static sections under the existing collapse/row contract.

Required changes: collapse variants and toggle handling; shared row visuals/activation; remove
special-case painting where it diverges from Todos/Subagents/Jobs.

Acceptance evidence: render tests show expanded/collapsed states for all six sections and row
activation actions still emit the prior actions.

## 8. Failure, cancellation, restart, and contention semantics

Collapse and selection are in-memory frontend state; restart starts from default expanded state.
Toggling a section never mutates daemon data. Missing/empty sections render their existing empty
state row consistently and remain collapsible. Rapid navigation cannot focus a removed Agent Runs
row.

## 9. Compatibility and migration

No storage, protocol or configuration change. Existing key bindings for section navigation remain;
only focus order changes deliberately. Other panels keep their sections.

## 10. Required tests

### Focused unit tests

- Section order constant and paint/focus parity.
- Collapse toggling for each of the six sections including empty states.

### Integration tests

- `cargo test -p codegg-tui --test tui_render -- tui_render` family cases for
  `session_panel`, `tui_side_panels`, `tui_main_buffer` covering headers, collapse, selection
  and activation.
- A test that no Agent Runs section/header is rendered or focusable in the session panel.

### Security and negative tests

- Absence of stale focus indices after section removal; navigation wrapping at first/last section.
- Render-cost guard still passes for the sidebar.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --test tui_render -- tui_render
cargo test -p codegg-tui --lib -- sidebar
python3 scripts/check_tui_render_cost.py
python3 scripts/check_tui_subagent_name_pool_isolation.py
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/tui.md` — session panel section order, collapse model, removal of Agent Runs.
- `docs/tui.md` — user-visible section list and collapse behavior.

## 13. Acceptance criteria

- All six sections (Todos, Subagents, Jobs, MCP servers, Skills, Snippets) collapse and expand.
- Keyboard selection and scrolling follow the visual order Todos → Subagents → Jobs → MCP servers
  → Skills → Snippets.
- Agent Runs no longer appears in the sessions panel while Subagents remains.
- MCP servers, Skills and Snippets use the same header/row interaction style as Todos, Subagents
  and Jobs, and existing activation behavior still works.

## 14. Stop conditions

- If removing Agent Runs would break a non-panel consumer that depends on its selection state,
  stop and report rather than deleting shared state.
- If a guard requires a disposition update for removed focus targets, update the sanctioned
  manifest/decisions rather than weakening the guard.

## 15. Closure evidence required

Commit(s) with the sidebar/session-section changes, focused test output, guard results, updated
docs, and a closure record recording any residual UI evidence.

## 16. Handoff notes

Use absolute paths into the candidate worktree; the default shell cwd is a different mixed
worktree that must not be touched. Keep changes frontend-local and preserve unrelated sections'
focus order.
