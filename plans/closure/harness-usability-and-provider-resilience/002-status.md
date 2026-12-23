# Harness Usability and Provider Resilience Milestone 002 — Closure Status

Status: closed 2026-12-15

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/002-display-polish-and-subagent-tab.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

## 1. Outcome

The folded Goal 2 / Goal 6 display polish is implemented. The status bar composes Model and
Reasoning adjacently regardless of their stored slot order: whenever both segments are visible,
Reasoning is painted immediately to the right of Model. The project-agent trust dialog now explains
what accepting permits, how to accept (`Enter` or `y`), how to deny (`n`), and that `Esc` dismisses
without granting trust; its hint line advertises `Enter/y allow · n deny · Esc dismiss · ↑↓ select`.

The subagent center tab no longer closes on `Esc`. `Esc` returns focus to the main buffer while the
tab and its run stay open and reselectable; `Shift+X` is the one key that closes the tab and still
does not stop the run. The subagent view shares the transcript scrollbar, reserving a one-column
gutter only when its wrapped content exceeds the viewport and staying full-width when it fits.
Opening a subagent from the tasks overlay or the sessions panel selects its center tab.

Streaming activity keeps the single 100 ms spinner cadence and adds a bounded pool of twelve
thinking/writing phrases that rotate every 30 frames (3 s) from a per-transition seed. Waiting,
retrying and running-tool phases keep their exact phase labels, the activity row is reserved from
the transcript allocation so a full transcript cannot clip it, and the state resets when a turn ends.

## 2. Work-package evidence

| WP | Change | Source | Tests |
|---|---|---|---|
| A — status line | Reasoning placed immediately after Model in the middle slot regardless of stored order | `crates/codegg-tui/src/components/status_segments.rs` | `the_slots_are_painted_left_then_middle_then_right` |
| A — trust dialog | 15-row preferred box with accept/deny/Esc copy and `Enter/y allow · n deny · Esc dismiss · ↑↓ select` hint | `crates/codegg-tui/src/components/dialogs/project_agent_trust.rs` | trust dialog render/key tests (Accept, Denied, y/n/Enter/Esc/repeated-Esc) |
| A — subagent tab | Esc returns to Main without closing; `Shift+X` closes only the tab; shared scrollbar with conditional gutter; overlay activation selects the tab | `crates/codegg-tui/src/app/mod.rs`, `crates/codegg-tui/src/app/render.rs`, `crates/codegg-tui/src/app/state/center_tabs.rs` | `the_tasks_overlay_opens_a_subagent_buffer_and_esc_returns_to_main`, `enter_on_a_subagent_row_opens_the_same_tab_the_sidebar_opens`, `a_transcript_longer_than_the_viewport_is_navigable_and_says_more_exists`, scrollbar geometry test |
| B — thinking spinner | Twelve-phrase deterministic pool rotating on the existing 100 ms cadence; activity row reserved; phase labels preserved | `crates/codegg-tui/src/components/spinner.rs`, `crates/codegg-tui/src/components/messages.rs` | `spinner` purity tests, `live_activity_line_reports_what_the_model_is_doing` |
| Live receipt | Isolated-HOME trust dialog copy/Esc/y flow and live subagent tab Esc/Shift+N/Shift+X flow | `/Users/davidbowman/projects/screenshots/workorder2/receipts/002-display-polish/` | `driver/run-002-live.sh` exit 0; 11 screenshots, 11 text captures, DB rows and provider events |
| Docs | Status-segment adjacency, trust dialog keys, subagent tab close/scroll contract, spinner phrases | `architecture/tui.md`, `docs/tui.md` | Dated Source verification entries added 2026-12-15 |

## 3. Verification

- `cargo test -p codegg-tui --lib -- status_segments`: 29 passed, 0 failed.
- `cargo test -p codegg-tui --lib -- project_agent_trust`: 2 passed, 0 failed.
- `cargo test -p codegg-tui --test tui_render -- tui_render`: 125 passed, 0 failed.
- `cargo test -p codegg-tui --test tui_render`: 1296 passed, 1 failed. The failure is the known
  pre-existing base failure `tui_main_buffer::an_error_outranks_a_running_phase_so_the_reason_is_never_buried`,
  recorded as failing on base `d087bfb49` in
  `plans/closure/sessionless-ide-surface-corrective/005-status.md`; it is not a regression from this milestone.
- `python3 scripts/check_tui_reasoning_surface.py`: passed (5/5).
- `python3 scripts/check_tui_render_cost.py`: passed.
- `python3 scripts/check_test_portfolio.py`: 19372/19372 passed; no new `#[test]` functions were added
  (assertions were folded into existing tests).
- `python3 scripts/check_test_assertion_quality.py`: passed.
- `python3 scripts/check_comment_budget.py`: passed after a deliberate re-bank with
  `python3 scripts/check_comment_budget.py --bank` (global 143440 lines / 1282635 words / ratio
  0.1262; only touched files' ceilings moved).
- `python3 scripts/audit_legibility.py --check`: passed.
- `scripts/verify.sh quick`: passed.
- `bash /Users/davidbowman/projects/screenshots/workorder2/receipts/002-display-polish/driver/run-002-live.sh`:
  exit 0 under isolated child HOME, daemon home, config and tui-test home.

## 4. Residual evidence

The live receipt lives in the work-order provenance directory
`/Users/davidbowman/projects/screenshots/workorder2/receipts/002-display-polish/`:

- `screens/trust-launch.png` shows the widened Agent Access dialog with the three instruction lines
  and the full hint row, with no clipping at 150×45.
- `text/trust-dismissed.txt` has no trust question and `db/trust-rows-after-esc.txt` is empty: `Esc`
  dismissed the dialog without recording a grant. On relaunch (`screens/trust-relaunch.png`) the
  question reappeared; pressing `y` reached `Ask anything` and recorded
  `<workspace>|allowed` in `db/trust-rows-after-accept.txt`.
- `screens/tasks-overlay.png` / `text/tasks-overlay.txt` show the `── Subagents ──` group with a live
  `<name> (general) · running` row. `screens/subagent-open.png` / `text/subagent-open.txt` show the
  opened subagent tab active in the strip (`▣ Main │ ● <name>`), the shared scrollbar gutter beside
  the overflowing child view, and the hint `Esc returns to the main buffer · Shift+X closes the tab`.
- `screens/after-esc.png` / `text/after-esc.txt` show the main transcript and the tab strip still
  showing `▣ Main │ ● <name>` with the hint gone. `screens/reselect-tab.png` shows `Shift+N`
  reselecting the same still-open tab. `screens/after-shift-x.png` / `text/after-shift-x.txt` show
  the tab strip gone while the main transcript remains.
- `screens/overlay-after-close.png` / `text/overlay-after-close.txt` show the running subagent row
  still listed after `Shift+X`; `provider-events-after-tab-close.txt` shows the synthetic provider's
  child SSE stream still held (`child_stall_holding`, no disconnect), so closing the tab did not stop
  the run. Display names are drawn from the curated pool per run, so the driver asserts structural
  text (`(general)`, `running`, `Main`, hint strings) rather than a fixed persona name.
- The synthetic provider is credential-free and loopback-only
  (`provider/mock_provider.py`); it issues one `task` spawn tool call, answers the parent's
  follow-up with `S007_PARENT_DONE`, and holds the child request open. Runtime fixtures live under
  the candidate worktree's owned `target/w2r002` and `target/w2t002` directories.
