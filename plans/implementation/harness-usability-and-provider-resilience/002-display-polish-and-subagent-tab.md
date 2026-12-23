# Harness Usability and Provider Resilience Milestone 002 — Display polish and subagent tab

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/002-status.md`

Repository baseline: `work/workorder2-20261215` at `7d6ecfe39`

Source roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`

Applicable ADRs:

- None required.

Primary class: polish

## 1. Objective

Deliver the folded Goal 2/Goal 6 display polish: reasoning immediately right of the model on the
status line; project-agent trust dialog explains how to accept; subagent tab does not close on Esc
and closes only on Shift+X, has a scrollbar, and is auto-selected when opened from the sessions
panel; streaming LLM output shows a thinking spinner at the bottom with rotating/random phrases.

## 2. Why this milestone is ready

All touched surfaces are frontend modules with existing tests. The subagent open action and center
tab activation already exist; the shared scrollbar and spinner primitives exist; the trust dialog
and status segments have focused tests. No daemon or protocol dependency is hard-required.

## 3. Current implementation evidence

- `crates/codegg-tui/src/components/status_segments.rs` has Model (middle slot, off by default) and
  Reasoning (on by default) segments; `components/status_bar.rs` drops the middle slot under width
  pressure.
- `crates/codegg-tui/src/components/dialogs/project_agent_trust.rs` asks the trust question with
  Yes/No, advertises `Esc dismiss, arrows select, Enter answer`, and supports y/n shortcuts; Esc
  closes the dialog without answering.
- `crates/codegg-tui/src/app/mod.rs` `open_subagent_tab` opens and activates the center tab
  from `OpenSubagentTab`, which session panel and dialog paths emit. `app/mod.rs` handles Escape
  by closing the active subagent view (`ui_state.subagents.close()`); `input.rs` dispatches
  Shift+X to `CloseCenterTab`. `app/render.rs` `render_subagent_view` computes extent/scroll
  and reports below-fold content in text but paints no scrollbar; the transcript owns the existing
  scrollbar renderer.
- `crates/codegg-tui/src/components/messages.rs` has fixed `ActivityPhase` labels
  (queued/approval wait/thinking/writing/running a tool/retrying); `ActivityIndicator::line`
  combines phase label, spinner glyph and elapsed seconds; `components/spinner.rs` owns the single
  100 ms cadence. The activity line is appended after the visible message window.
- Existing tests: `components/dialogs/project_agent_trust.rs` tests, `status_segments.rs` tests,
  render families; guards include `check_tui_reasoning_surface.py` and toast/refusal dispositions.

## 4. Invariants that must not regress

- One spinner cadence (`components::spinner`, 100 ms); no second animation timer.
- Esc no longer closes the subagent tab; only Shift+X does; the underlying run is not stopped by
  tab close or focus change.
- The shared scrollbar stays the only transcript/subagent scrollbar primitive.
- Trust dialog still requires an explicit affirmative answer; Esc never grants trust.
- Status bar narrow-width behavior remains truthful and guard-compliant.

## 5. Scope

### In scope

- Status segment order: model immediately followed by reasoning.
- Trust dialog copy/hint that clearly explains how to accept (Enter/y) and that Esc dismisses
  without granting.
- Subagent tab Esc behavior, scrollbar, auto-selection from sessions panel.
- Streaming spinner at the bottom of the streaming assistant text with a pool of thinking phrases
  that change as the agent progresses.

### Explicitly out of scope

- Changing model truthfulness reconciliation (Milestone 008) beyond segment ordering.
- New spinner widgets elsewhere; altering tool/retry phase semantics.
- Changing center-tab close key ownership beyond the subagent tab requirement.

## 6. Required production changes

### Frontend or operator surface

- **Status segments:** render Reasoning immediately to the right of Model whenever both are shown;
  update slot layout/width tests so the ordering is deterministic.
- **Trust dialog:** update title/body/hint to explain accept keys (Enter/y on Yes) and dismissal
  (Esc closes without granting); keep explicit answer semantics and tests for y/n/Enter/Esc.
- **Subagent tab:** remove the Escape close path for the active subagent tab; Esc may leave focus
  for the main buffer if center-tab navigation requires it, but the tab and run remain open and
  reselectable; only Shift+X closes the tab. Ensure `OpenSubagentTab` from the sessions panel
  selects/activates the subagent tab (same effect as picking a file). Render the shared scrollbar
  for the subagent view driven by its extent/scroll state.
- **Streaming spinner:** within the LLM assistant message area, render a bottom activity spinner
  while streaming/thinking; select phrases from a bounded pool and change them as the agent
  progresses (phase transitions and/or a slower rotation on the same cadence), without replacing
  the phase-accurate states for approval wait/retrying/tool. Keep the line after the visible text
  window and preserve render-cost bounds.

### Documentation and static guards

- Update `architecture/tui.md` and `docs/tui.md` for close/scroll/focus and spinner behavior.
- Re-run toast/refusal/legibility guards; use sanctioned manifest writers if any sink message text
  changes.

## 7. Ordered work packages

### Work package A — Status line, trust dialog, subagent tab behavior

Required changes: reorder segments; trust copy; Esc and auto-select; scrollbar reuse.

Acceptance evidence: unit/render tests plus tui-test receipt showing trust dialog hint and
subagent tab surviving Esc and closing on Shift+X.

### Work package B — Streaming thinking spinner

Required changes: phrase pool + deterministic selection, bottom placement relative to streamed
text, single cadence.

Acceptance evidence: component tests for phrase change on progress and no extra timer; render test
showing spinner below streamed lines.

## 8. Failure, cancellation, restart, and contention semantics

No durable state is introduced. Closing a subagent tab with Shift+X only closes the frontend tab;
the run keeps its existing lifecycle. Esc must not cancel or close the run. If the subagent view
shrinks or scroll extent changes, the scrollbar thumb clamps safely. Spinner state resets when the
turn ends or errors.

## 9. Compatibility and migration

No protocol or storage change. Existing status segment config keys remain; display order changes
deliberately. Existing trust grant semantics and stored decisions are untouched.

## 10. Required tests

### Focused unit tests

- Status middle slot order model → reasoning.
- Trust dialog copy and key behavior (Enter/y accept, n deny, Esc close without answer).
- Spinner phrase changes with progress and deterministic seeding; one cadence.
- Subagent scrollbar geometry.

### Integration tests

- TUI render tests for subagent view scrollbar, Esc not closing tab, Shift+X closing tab.
- Sessions panel `OpenSubagentTab` test asserting active tab state.
- `tui-test` live receipt under an isolated HOME for dialog hint and tab keys.

### Security and negative tests

- Esc/Esc-plus-arm behavior does not answer Yes or close the subagent tab.
- No secret strings in trust/subagent surfaces.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib -- status_segments
cargo test -p codegg-tui --lib -- project_agent_trust
cargo test -p codegg-tui --test tui_render -- tui_render
python3 scripts/check_tui_reasoning_surface.py
python3 scripts/check_tui_render_cost.py
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/tui.md` — center-tab close contract for subagent tab, scrollbar sharing, status
  segment order, spinner phrase cadence.
- `docs/tui.md` — trust dialog keys, subagent tab keys and auto-focus, spinner behavior.

## 13. Acceptance criteria

- Reasoning appears to the right of the model in the status line.
- Trust dialog explains how to accept; accepting requires explicit answer.
- Esc does not close the subagent tab; Shift+X does; the tab is auto-selected when opened from the
  sessions panel; a scrollbar is visible when content exceeds the view.
- While the model streams/ thinks, a spinner with changing thinking phrases appears at the bottom
  of the assistant text at the single spinner cadence.

## 14. Stop conditions

- If an existing guard or accepted close-key contract forbids changing Esc behavior for center tabs,
  stop and report the contract conflict rather than weakening the guard.
- If auto-select requires a daemon change, stop and report.

## 15. Closure evidence required

Focused test output, tui-test screenshot/receipt in the work-order provenance directory, guard
results, docs update, closure record.

## 16. Handoff notes

Use absolute candidate paths and isolated HOME/daemon/tui-test state for live receipts. Do not
touch the pre-existing mixed worktree. Record exact key names chosen for any new binding in docs.
