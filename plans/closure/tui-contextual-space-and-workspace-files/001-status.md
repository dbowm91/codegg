# TUI Contextual Space Menu Milestone 001 — Closure Status

Status: **closed** (2026-12-18)

Implementation plan:
`plans/implementation/tui-contextual-space-and-workspace-files/001-contextual-space-menu.md`

Source roadmap:
`plans/subsystems/tui-contextual-space-and-workspace-files-roadmap.md` (M001)

Repository baseline: `a44582b7e` (branch `feat/auto-20261217-8ab62ae2`)
Implementation commit: `c76aee70c24fd8369be74628432b01f793d98b17`
Live receipt: `/Users/davidbowman/projects/screenshots/workorder4/receipts/m001-space-menu/`

## 1. What landed

- **Shared renderer** — `crates/codegg-tui/src/components/space_menu.rs` owns
  `SpaceMenuEntry`/`SpaceMenuView` and `render_space_menu`: one bordered
  lower-right overlay that clears its own rect, paints a key column, labels,
  disabled styling, submenu markers, path title, `<space> close` footer and a
  truthful `(no actions)` empty line, and clips when the terminal is small.
- **Single visibility authority** — `App::ui_state.space_menu` holds
  `SpaceMenuState` (`app/state/space_menu.rs`: open flag, owning surface,
  editor `MenuPath`, submenu path, stale-navigation context).
  `app/space_menu_dispatch.rs` derives the surface, reconciles the open state
  at each dispatch/render boundary, toggles on `space`, closes on `Esc`,
  modal/dialog open and route/tab/session change, and keeps panel-selection
  chords live while the menu is open so switching panels recomputes entries
  in place. Editor `EditorPrefix` state is synchronized at the same boundary
  so a second `space` closes the editor menu.
- **Contextual providers** — editors read `EditorKeymap::menu_view` at the
  current `MenuPath`; the composer derives its rows from
  `composer_claims::composer_verb_entries()` plus `y copy selection`, `? help`
  and active turn stop/start controls; the files tree and docked side panels
  derive rows from their existing key/hint authorities
  (`SidePanelHost::composer_hints`, files-tree keys). A surface with no
  entries renders the empty menu.
- **Composer hint row removed** — deleted `composer_hint_row`,
  `render_composer_hints`, the hint-row branch of `composer_hint_text_bounded`
  and `fit_row`, `llm_buffer_key_hints`, `situational_facts`,
  `FrameClaims::hint_rows` and `FramePlan::hint` with their reservation and
  painting calls. Todo/pending-work reservations remain. Safety and turn
  facts moved to always-visible footer `StatusNotice`s
  (`App::status_notices`): armed exit, resize mode, pending shell ask, chat
  seed, agents blocked, queued count, stop/start controls and last error.
- **Help migration** — `space` is no longer bound to `InputAction::Help` in
  either input map; `?` remains help. `HelpRoute::Chord` and its copy path are
  retired; `y copy selection` is reachable through the composer space menu.
- **Guards and docs** — render-invariant baseline I6 retired with its deleted
  producer; `architecture/tui.md`, `docs/tui.md`,
  `.opencode/skills/tui/SKILL.md` and `AGENTS.md` updated; ADR-0042 carries a
  dated partial-supersession pointer to ADR-0100; comment/skill budgets and
  the test portfolio ceiling were re-banked through their sanctioned
  commands.

## 2. Acceptance criteria to evidence

| Criterion | Evidence |
|---|---|
| `space` opens/closes one lower-right top-most menu with unified appearance | `render_space_menu` is called last in `App::render`; `composer_space_toggles_the_menu_without_inserting_a_space` and render-family tests pass; live receipt captures the same box shape on the LLM composer and the Session panel. |
| Contextual entries update while another panel is selected with the menu open | provider tests in `space_menu_dispatch.rs`; live receipt `menu-panel-switch` (`Ctrl+Alt+S` → Session entries) and `menu-switch-back` (`Shift+Left` → composer entries). |
| No composer hint row exists in any situation; todo/pending strip kept | removed symbols and layout claims; `no_composer_hint_row_is_reserved_or_painted_in_any_mode_or_route` passes across Home/Session/Workspace/Editor × Normal/Insert; live receipt initial Insert/Normal/final frames forbid `Esc normal` and `space help`. |
| `?` opens help, `space` never does, Insert/filter insert space as text | `input::space_is_not_help_and_question_mark_remains_help`; `composer_claims_space_text`/panel text claims; editor `the_editor_space_menu_toggles_closed_on_space_and_esc`; dispatch tests. |
| Safety/status facts stay visible without opening the menu | footer notices in `App::status_notices`; `the_footer_carries_the_safety_facts_the_hint_row_used_to_hold` passes for armed exit, resize, pending shell ask, queued prompt, denied trust, working/stopped controls, chat seed and last error; live receipt final footer shows the status facts. |
| tui-test proves toggle, no hint row and dynamic panel switch | receipt at `/Users/davidbowman/projects/screenshots/workorder4/receipts/m001-space-menu/` (`receipt.md`, `driver/run-m001-space-menu.sh`, seven text captures, seven PNG screenshots, `provenance.txt`, `captures.log`). |

## 3. Verification commands and results

- `scripts/verify.sh quick` — exit 0; `guards: 149 passed, 0 failed`
  (plain tier, 81.6s); workspace type-check finished clean.
- `cargo test -p codegg-tui --lib -- space` — **222 passed, 0 failed**
  (3749 filtered out).
- `cargo test -p codegg-tui --test tui_render` — **1285 passed, 12 failed**;
  the 12 failures are the pre-existing failures verified at HEAD `26ad9ae6f`
  before this milestone: four `tui_composer_undo` members, four
  `tui_panel_docking` members, `tui_panel_placement::the_swap_says_what_the_vacated_edge_became`,
  two `user_prompt_queue_box` members and
  `workspace_m005_selected_project_chat::session_submit_refuses_ambiguous_selected_workspace_without_fallback`.
  The M001 render tests (missing hint row and footer fact coverage) pass.
- `cargo test -p codegg-tui --lib` — **3966 passed, 4 failed, 1 ignored**;
  the four failures are the pre-existing HEAD failures: two
  `async_cmd_tests` remote/socket input-path tests and two
  `command_route_tests` (`a_frontend_effect_is_dispatched_from_the_declared_action`,
  `the_models_fold_gives_each_form_its_own_kind`). No new lib failure.
- `cargo fmt --all -- --check` — exit 0.
- `python3 scripts/check_tui_render_invariant_baseline.py --self-test` —
  13 cases passed; the check reports 2 advertised-key and 0 contrast entries,
  all reproduced and none added unbanked (I6 retired).
- `python3 scripts/check_test_portfolio.py --bank --reason 'M001 contextual space menu shared renderer, state and dispatch tests'`
  — banked ceiling 19669; recheck passes (19669 functions, ceiling 19669).
- `python3 scripts/check_comment_budget.py --bank` and
  `python3 scripts/check_first_party_skills.py --bank` — re-banked after the
  doc/skill edits; both guards pass in `scripts/verify.sh quick`.
- Historical pre-existing failure status was verified at detached HEAD
  `26ad9ae6f` before M001 landed; no guard or test was weakened to hide them.

## 4. Documentation diff summary

- `architecture/tui.md`: space-menu module/state/provider contract, removed
  hint row and layout claims, footer notice facts, `?` help and copy-verb
  placement, dialog-map/chat keybar updates, dated source verification.
- `docs/tui.md`: `space` toggle, `?` help, contextual menu entries per
  panel, removed hint row, footer facts, dated source verification.
- `.opencode/skills/tui/SKILL.md`: module map, overlay/provider rules,
  composer menu/help/copy rules, dated source verification.
- `AGENTS.md`: main-buffer note updated to no hint row, space menu and footer
  facts within the doc byte budget.
- `plans/adrs/ADR-0042-composer-normal-mode-key-ownership.md`: dated
  partial-supersession pointer to ADR-0100 (original decision body kept).

## 5. Receipt and cleanup

Receipt package:
`/Users/davidbowman/projects/screenshots/workorder4/receipts/m001-space-menu/`.
It records the clean-tree HEAD `c76aee70c`, binary SHA-256
`ce3dd777f005422a7097aff0260c30abcc8aebe676c49de67bd3298c48c34157`,
`tui-test 0.1.1`, and `150x45` captures of initial Insert/Normal frames, the
open composer menu, the closed menu, the open menu after `Ctrl+Alt+S` on the
Session panel, the open menu back on the LLM composer after `Shift+Left`, and
the final footer frame. The isolated runtime root `/private/tmp/m001-space-menu`
and receipt daemon session were closed and removed after capture.

## 6. Residue

- M002–M004 remain ready for subsequent workorder 4 goals; this milestone
  intentionally makes no files-panel mutation or git-awareness change.
- The 12 `tui_render` and 4 `codegg-tui --lib` pre-existing HEAD failures
  remain red and are recorded here rather than hidden; any later workorder
  milestone that touches their owners must report them again if they persist.
- No remote push was performed (standing local-only constraint).

## Source verification

Checked 2026-12-18 against commit `c76aee70c` for the new/updated modules
(`components/space_menu.rs`, `app/state/space_menu.rs`,
`app/space_menu_dispatch.rs`, `app/mod.rs`, `app/render.rs`, `layout.rs`,
`input.rs`, `composer_claims.rs`, `commands/editor.rs`, `docs/tui.md`,
`architecture/tui.md`, `.opencode/skills/tui/SKILL.md`) and re-ran the
focused tests, guards, and live receipt listed above.
