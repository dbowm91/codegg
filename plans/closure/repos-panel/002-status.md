# Repos Panel Milestone 002 — Closure Status

Status: **closed** (2026-12-19)

Source implementation plan:

- `plans/implementation/repos-panel/002-panel-integration-and-focus-keymaps.md`

Source subsystem roadmap:

- `plans/subsystems/repos-panel-roadmap.md` (RP002)

Repository baseline reviewed: `4b882acb6` on `feat/auto-20261217-8ab62ae2`

Implementation commits:

- `4b882acb6` — feat(tui): integrate Repos panel with /panels and temporary focus keymaps

Live receipt: `/Users/davidbowman/projects/screenshots/workorder5/receipts/rp002-panel-integration/`

## 1. Executive finding

RP002 is complete. Repos is a first-class panel in `/panels` and opens through
`/repos` with normal `Shift+H/J/L` docking; `[` temporarily replaces the left
edge with Repos and restores the exact prior left state (including hidden), `]`
temporarily replaces the right edge with Session and restores the prior right
state (including no right panel), and `\` hides every panel edge for focus view
and restores all slots/selection/focus exactly. Temporary overrides and focus
view remain frontend-only: they never call layout persistence and
`layout_map()`/`persisted_panel_at` report the pre-override base layout. Local
`[`/`]`/`\` owners (Insert text, editor route, focused panels, modals) and the
`F`/`Shift+F` project-picker bindings are preserved. Production code, focused
unit and `tui_render` tests, static guards, `scripts/verify.sh quick` (exit 0)
and a clean-tree tui-test receipt (26 text captures and 26 PNG screenshots)
verify all seven acceptance criteria. One pre-existing config-layer limitation
uncovered by the receipt (fresh-profile global YAML writer restricted to
`connections.<id>`) is recorded in §10 as an external follow-up; it is not
introduced by RP002 and does not block the RP002 capability.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| 1. Repos appears in `/panels` and can be docked with existing `Shift+H/L/J` like `/files` | `SidePanelId::Repos` panel catalog and manager list; `the_manager_lists_and_selects_repos`, `every_viewer_box_docks_from_the_one_shared_gesture`; receipt 02–07 (`/panels` filter `repos`, Enter loads Repos, `Shift+H` left, `Shift+J` bottom, then Files right) | pass | Repos is a full panel row; the panel manager's filter matches name, title and hint. |
| 2. `/repos` opens the Repos panel and behaves like `/files` for placement/opening | Command catalog + TUI route test `the_repos_command_opens_the_repos_box_and_docks_to_left_and_bottom` in `commands/editor_tests.rs`; receipt 04–06 | pass | The Repos box docks left/bottom through the shared viewer docking path. |
| 3. `[` toggles left to Repos and a second `[` restores prior left panel (e.g. files ↔ repos or none ↔ repos) | `SidePanelHost::toggle_left_repos`, `commands::panels::toggle_left_repos` with materialize+rollback; tests `left_repos_toggle_restores_visible_left_panel_exactly`, `left_repos_toggle_restores_a_hidden_left_edge`, `toggle_left_repos_materializes_repos_and_restores_hidden_left_edge`, `toggle_left_repos_restores_a_visible_left_panel`, `left_repos_toggle_shows_repos_and_restores_files_and_hidden_left_edges`; receipt 09–10, 19–20 | pass | Restores the complete `PanelSlot` state (panel, visibility, history); from focus view `[` exits focus view, shows Repos, then unwinds in order. |
| 4. `]` toggles right to Session and a second `]` restores original right state including no panel | `SidePanelHost::toggle_right_session`, `commands::panels::toggle_right_session`; tests `right_session_toggle_restores_hidden_right_edge`, `right_session_toggle_restores_another_panel_and_its_history`, `toggle_right_session_restores_another_panel_and_no_right_panel`, `right_session_toggle_restores_another_panel_and_no_right_panel`; receipt 11–15 | pass | Covers Files→Session→Files, Session→Session restore, and no-right-panel→Session→no-right-panel. |
| 5. `\` hides all left/right/bottom panels for focus view and a second `\` restores all exactly; persisted layout config unchanged by all temporary toggles | `FocusViewSnapshot`, `toggle_focus_view`, `settle_temporary_layout`, `layout_map()`, `persisted_panel_at`; tests `focus_view_hides_and_restores_every_edge_and_focus`, `temporary_layers_never_reach_the_persisted_layout`, `focus_view_hides_every_panel_and_restores_the_frame`, `temporary_toggles_leave_the_persisted_layout_and_sidebar_flag_untouched`; receipt 16–18, 22–24, 26 and `logs/persisted-layout.txt` | pass | Restart capture 26 shows only the manager-persisted right `Files` layout; temporary Repos override and focus view are gone. |
| 6. Local `[`/`]` bindings in editor/chat/queue/security review and existing `F`/`Shift+F` project-picker behavior remain working | Main-composer Normal gate `App::main_composer_normal_context`; tests `panel_toggles_are_normal_only_in_both_builtin_maps`, `backslash_toggles_focus_view_and_picker_keeps_f_and_shift_f`, `brackets_and_backslash_are_text_while_composing`, `focused_panel_and_modal_own_the_panel_toggle_keys`, `panel_toggle_keys_do_not_steal_the_editor_route_bindings`; receipt 21 (Insert literals `[]\`), 25 (focused Files keeps keys), 22–23 (dialog above focus view) | pass | Bare `\` project-picker alias removed; picker remains on `F`/`Shift+F`; `Ctrl+\` unchanged; bindings are gated on the main composer Normal context. |
| 7. tui-test proves functionality; focused tests and `scripts/verify.sh quick` pass; completion receipted under workorder-5 | Receipt package `receipt.md`, `captures.log`, 26 captures at clean `4b882acb6`; focused tests 152 lib / 36 placement / 1 docking; `scripts/verify.sh quick` exit 0; static guards pass | pass | No model turn or provider used; no `full` run and no push. |

Additional plan requirements:

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Unavailable Repos materialization restores the prior slot and shows a bounded message | `left_toggle_rolls_back_and_explains_when_a_box_owns_docking` in `commands/panels.rs`; `toggle_left_repos` removes any Repos dialog/dock target, calls `toggle_left_repos()` back, and emits bounded `Usage` notice `"Repos panel unavailable — restored the previous left panel"` | pass | Covers the failure path where the Repos box owns docking; no blank slot remains. |
| Rapid repeated toggles keep two states; independent edges preserve the other snapshot; dialogs above focus view return to focus view | `both_edges_toggle_independently_preserving_the_other_snapshot`, `a_modal_dialog_during_focus_view_keeps_the_focus_view_layer`, `focus_view_and_left_repos_layers_unwind_in_order`, `left_toggle_after_focus_view_shows_repos_and_unwinds_in_order`; receipt 22–24 | pass | Focus view stacks over the base slots; dialog close does not drop focus view. |
| Layout mutations settle temporary layers before changing base layout | `layout_mutations_settle_temporary_layers_first`, `cycling_placement_settles_overrides_and_keeps_the_base_panel`, `selecting_a_panel_settles_only_its_edges_override`; `dock_open_box`/`move_manager_panel`/`set_panel_placement`/`cycle_panel_placement` call `settle_temporary_layout` | pass | Prevented temporary Repos from leaking into the persisted layout in the receipt. |
| Persisted layout writes only from normal layout operations; `panel_layout` schema unchanged | `persist_panel_placement` unchanged in shape; `with_layout` decodes existing `panel_layout`; receipt move wrote `{"bottom":"repos","left":"sessions","right":"files"}` with `panel_placement: right` | pass | Latent bottom/left entries are base slot values from normal docking, not temporary overrides. |

## 3. Production implementation evidence

- `crates/codegg-tui/src/panels/mod.rs` — added `FocusViewSnapshot`,
  `left_override`/`right_override` snapshots on `SidePanelHost`, exact-slot restore
  (panel, visibility, history), `toggle_left_repos()`, `toggle_right_session()`,
  `toggle_focus_view()`, `settle_temporary_layout()`, `layout_map()` and
  `persisted_panel_at` ignoring overrides/focus view, visibility/selection
  coercion, and host tests covering restore, layering, independence and persistence.
- `crates/codegg-tui/src/commands/panels.rs` — added command-layer
  `toggle_left_repos` (with Repos materialization and rollback notice),
  `toggle_right_session` and `toggle_focus_view`; settled temporary layers in
  `move_manager_panel`/`set_panel_placement`/`cycle_panel_placement`/`dock`;
  command tests for rollback, normal-only gating, picker migration, persisted
  layout and independent edge restore.
- `crates/codegg-tui/src/input.rs` — added `ActionKey::ToggleLeftRepos`,
  `ToggleRightSession`, `ToggleFocusView`; bound `[`, `]` and `\` in the built-in
  keymaps; removed bare `\` from `OpenProjectPicker` while retaining
  `F`/`Shift+F`; help rows and normal-only tests updated.
- `crates/codegg-tui/src/app/mod.rs` — gated the three actions on
  `main_composer_normal_context` (not raw input mode or panel-focused/modal
  surfaces) and dispatched them to the command layer.
- `crates/codegg-tui/src/components/dialogs/panel_manager.rs`,
  `crates/codegg-tui/src/commands/editor_tests.rs`,
  `crates/codegg-tui/tests/tui_render/tui_panel_docking.inc`,
  `crates/codegg-tui/tests/tui_render/tui_panel_placement.inc`,
  `crates/codegg-tui/tests/tui_render/tui_project_picker.inc` — updated manager
  expectations, command route and render tests for Repos in `/panels`, docking,
  temporary toggles, focus view, Insert literals and focused-panel ownership.
- `architecture/tui.md`, `docs/tui.md`, `.opencode/skills/tui/SKILL.md` — updated
  panel inventory (4 bespoke, 30 hosted of `SidePanelId::ALL`), temporary toggle
  and focus-view contract, key tables, picker binding `Shift+F`/`F` and dated
  source verification notes.
- Sanctioned manifest banking only (no hand edits): `docs/comment-budget.toml`
  (145093 comment lines, 1297793 words, ratio 0.1226),
  `docs/skill-budget.toml` (344580 bytes), `docs/test-portfolio.toml`
  (19868 functions, reason recorded).

No daemon, protocol, storage, migration or authorization code changed.

## 4. Verification executed

### Commands run

```bash
cargo fmt --all
cargo fmt --all -- --check
cargo test -p codegg-tui --lib -- input::tests panels::tests commands::panels::tests components::dialogs::panel_manager::tests panel_toggle_keys_do_not_steal_the_editor_route_bindings
cargo test -p codegg-tui --test tui_render -- tui_panel_placement:: --skip the_swap_says_what_the_vacated_edge_became
cargo test -p codegg-tui --test tui_render -- tui_panel_docking::every_viewer_box_docks_from_the_one_shared_gesture
scripts/verify.sh quick
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_tui_composer_keymap_drift.py
python3 scripts/check_tui_composer_key_authority.py
python3 scripts/check_tui_files_keymap_drift.py
python3 scripts/check_tui_files_no_local_fs.py
python3 scripts/check_comment_budget.py
python3 scripts/check_test_portfolio.py
python3 scripts/check_toast_disposition.py
python3 scripts/check_no_session_named_refusals.py
python3 scripts/check_first_party_skills.py
python3 scripts/check_doc_budget.py
git diff --check
# live receipt
# driver: /Users/davidbowman/projects/screenshots/workorder5/receipts/rp002-panel-integration/driver/run-rp002-panel-integration.sh
```

### Results

- `cargo fmt --all -- --check` — exit 0.
- Focused lib suite (log `/tmp/rp002-held-lib.log`) — **152 passed, 0 failed**
  (input, panels, commands::panels, panel_manager tests plus the cross-cutting
  editor-route key-authority test).
- `tui_render` placement suite (log `/tmp/rp002-held-render.log`) — **36 passed,
  0 failed**, skipping one pre-existing baseline failure
  (`tui_panel_placement::the_swap_says_what_the_vacated_edge_became`; untouched by
  this diff).
- `tui_render` docking test (log `/tmp/rp002-held-dock.log`) — **1 passed**.
- `scripts/verify.sh quick` (log `/tmp/rp002-quick.log`) — **exit 0**, ending
  `"Quick verification passed."`
- All listed static guards — exit 0; `git diff --check` clean.
- Full `codegg-tui --lib` run (log `/tmp/rp002-lib-full.log`) — **4092 passed,
  6 failed, 1 ignored**; failures are the known baseline set:
  `async_cmd_tests::attach_mode_with_a_remote_channel_still_uses_the_remote_input_path`,
  `async_cmd_tests::socket_daemon_mode_never_takes_the_remote_input_path`,
  `command_route::command_route_tests::the_models_fold_gives_each_form_its_own_kind`
  (pre-existing), and three `commands::interactive_terminal::tests::*` failures
  that pass in isolation (known full-concurrency artifact).
- Live tui-test receipt (log `/tmp/rp002-driver-run10.log`) — **driver exit 0**,
  last line `RECEIPT COMPLETE`; 26 text captures and 26 PNG screenshots at clean
  `4b882acb6`; all assertions passed; persisted-layout evidence in
  `logs/persisted-layout.txt`.
- Not run: `scripts/verify.sh full` (prohibited by workorder rule); no push.

## 5. Invariant review

- **Temporary overrides/focus view never written to config or persisted layout**:
  `toggle_left_repos`/`toggle_right_session`/`toggle_focus_view` mutate only host
  slots/snapshots and never call `persist_panel_placement`; `layout_map()` reads
  `persisted_panel_at` which unwraps overrides and the focus-view snapshot.
  Covered by `temporary_layers_never_reach_the_persisted_layout`,
  `temporary_toggles_leave_the_persisted_layout_and_sidebar_flag_untouched` and
  receipt 26.
- **Exact restore of prior slot state including hidden/panel identity/history**:
  the snapshot stores full `PanelSlot` values and focus-view stores all slots plus
  selected placement and focus flag; covered by host tests and receipt 09–20.
- **Local component/dialog/editor bindings take precedence**: actions gate on
  `main_composer_normal_context`; bare `\` picker alias removed while `F`/`Shift+F`
  remain; `Ctrl+\` untouched; covered by keymap and route tests and receipt 21,
  25, 22–23.
- **Existing `/files`, `/panels`, docking and layout persistence behavior
  unchanged when new shortcuts unused**: `dock`/`occupy`/`release_to` semantics
  preserved; only `settle_temporary_layout` added before layout mutations;
  existing placement/docking suites and receipt 01–07 pass.
- **All panel mutations go through daemon authority; no storage/protocol changes**:
  this milestone is frontend-only plus command catalog entry; no new request,
  table, migration or authority path; existing TUI no-local-FS guards pass.

## 6. Failure and recovery review

- **Duplicate/repeated input**: repeated `[`/`]`/`\` toggles flip between exactly
  two states; layers unwind in order when focus view is active; tested by
  `both_edges_toggle_independently_preserving_the_other_snapshot`,
  `focus_view_and_left_repos_layers_unwind_in_order` and
  `left_toggle_after_focus_view_shows_repos_and_unwinds_in_order`.
- **Cancel/close races**: modal dialogs opened over focus view do not drop the
  snapshot; closing returns to focus view (receipt 22–23,
  `a_modal_dialog_during_focus_view_keeps_the_focus_view_layer`). Focused panels
  and modals retain `[`/`]`/`\` ownership.
- **Restart**: temporary layers are not persisted; relaunch restores the
  persisted layout only (receipt 26; config file read back in `logs/persisted-layout.txt`).
- **Partial persistence failure**: layout save errors surface via the existing
  `Layout not saved: …` toast without rolling back the in-memory frame; the
  receipt observed the fresh-profile YAML refusal through that path (§10).
- **Contention/resource release**: synchronous local state transitions only; no
  async handles or daemon resources added. Repos materialization rollback clears
  any opened dialog/dock target and restores the prior left slot
  (`left_toggle_rolls_back_and_explains_when_a_box_owns_docking`).
- **Malformed input / bounds**: no new wire or storage input; keys are fixed
  single-character actions; materialization failure produces a bounded notice.

## 7. Migration and compatibility review

- No schema, storage, migration, protocol or DTO change; `STORAGE_LAYOUT_VERSION`
  unchanged.
- Persisted config keys `panel_placement` and `panel_layout` and their existing
  values decode unchanged; `Repos` uses its existing config key from RP001.
- Keymap compatibility: bare `\` now toggles focus view instead of opening the
  project picker; picker remains on `Shift+F`/`F`, and `Ctrl+\` behavior is
  retained. Local `[`/`]` bindings in editor/dialogs are untouched.
- Rollback limitation: none beyond reverting the feature commit; no data written.

## 8. Security review

- No authority or authorization change; toggles are UI-only and do not spawn
  processes, read the local filesystem, open network connections or mutate the
  daemon.
- Repos materialization still goes through the existing dialog/dock path with
  bounds; failure restores the prior slot and shows a bounded Usage notice.
- No secrets in code, tests or receipt; receipt config uses only the dummy
  literal token `rp002-local-dummy-token` and no provider/model turn.
- Guards `check_tui_files_no_local_fs.py`, `check_tui_composer_key_authority.py`,
  `check_tui_composer_keymap_drift.py`, `check_command_catalog_ownership.py`,
  `check_toast_disposition.py` and `check_no_session_named_refusals.py` pass.

## 9. Documentation and operations

Updated with dated `## Source verification` (2026-12-19):

- `architecture/tui.md` — bespoke/hosted panel inventory, `### Temporary panel
  toggles and focus view (RP002)` contract (snapshot model, toggles, focus view
  interaction, dialog behavior, settle rules, persisted layout helpers),
  `is_normal_only` ownership notes, picker binding `Shift+F`/`F`, Repos in
  `/panels` and `/repos`.
- `docs/tui.md` — keybinding rows for `[`, `]` and `\`, temporary toggles/focus
  view user behavior, Repositories panel note, picker binding update.
- `.opencode/skills/tui/SKILL.md` — temporary toggles/focus view invariant with
  symbol citations and inline verification-line facts.
- Planning: this closure record;
  `plans/implementation/repos-panel/002-panel-integration-and-focus-keymaps.md`
  status implemented; `plans/subsystems/repos-panel-roadmap.md` RP002 closed;
  `plans/registry.md` active/detailed/recently-closed/dated entries updated.
- Live receipt package `receipt.md` records reproduction, environment and
  capture assertions.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| medium | Pre-existing fresh-profile global config persistence defect: `global_config_path()` falls back to `…/codegg/codegg.yaml` when no global config exists, but `config_write::splice_yaml_delta` refuses non-`connections.<id>` deltas (`"YAML writes are limited to one connections.<id> entry"`). Observed in an isolated fresh-profile probe when the panel manager moved Files: toast `Layout not saved: … YAML writes are limited to one connections.<id> entry`; no config file was written. | On a fresh profile with no existing global config file, panel layout/hotkey/theme preference writes that use the Global layer fail until a JSONC/JSON global config exists. Pre-existing in `crates/codegg-config`; not introduced by RP002; the receipt seeds a standard `codegg.jsonc` global layer and records the restriction in receipt §5. | Follow-up corrective on the config layer (either write top-level YAML deltas in the splicer/choose a writable default global filename while preserving the documented discovery order) with tests for fresh-profile `apply_deltas`; not in RP002 scope per plan §14 stop conditions. |
| low | Restarted TUI shows the persisted right `Files` panel title with an empty placeholder body; hosted panel content is not persisted across restart (existing behavior). | Capture 26 proves layout persistence and absence of temporary overlays, not Files tree content after restart. | Existing hosted-panel contract; no RP002 action; noted in receipt §5. |
| low | Pre-existing `tui_render` baseline failure `tui_panel_placement::the_swap_says_what_the_vacated_edge_became` was skipped in the focused placement run; full TUI lib has the recorded 6 baseline failures. | Verification excludes known unrelated failures; no regression introduced by RP002 (3 `interactive_terminal` failures pass in isolation). | Existing baseline tracked by prior closures; keep reporting faithfully in future receipts. |
| low | Receipt uses `tui-test` scenario at `150x45` with a seeded `{}` `codegg.jsonc` global layer; no provider/model turn is exercised. | Receipt scope is panel UI, command routing and config persistence, not model execution (covered by RP001 and later workorders). | Future milestones needing live model turns supply their own provider fixture/receipt. |

## 11. Roadmap disposition

Milestone closed and next dependency may proceed. RP002 is closed; RP003
(`plans/implementation/repos-panel/003-remote-hosts-and-repos-integration.md`)
remains blocked on remote-workspace R003 and R005 closure per the roadmap's
recorded dependency. No roadmap revision is required.

## 12. Registry updates

- `plans/registry.md` active roadmap table row and detailed active-milestone row
  updated: RP002 set to closed 2026-12-19 with plan, closure record and receipt;
  RP003 remains blocked on remote R003/R005 closure.
- `plans/registry.md` newly added row in `## Recently closed or conditionally
  closed work` for RP002.
- `plans/registry.md` dated `## Source verification` entry appended recording
  implementation commit `4b882acb6`, verification, banking, live receipt and
  no-push constraint.
- `plans/subsystems/repos-panel-roadmap.md` §12 milestone status row RP002 set to
  closed with closure record; `Source verification` paragraph appended.
- `plans/implementation/repos-panel/002-panel-integration-and-focus-keymaps.md`
  status set to implemented with closure record and implementation commit.

## Source verification

2026-12-19: checked against commit `4b882acb6` (`panels/mod.rs`,
`commands/panels.rs`, `commands/editor_tests.rs`, `input.rs`, `app/mod.rs`,
`components/dialogs/panel_manager.rs`, `tests/tui_render/tui_panel_placement.inc`,
`tests/tui_render/tui_panel_docking.inc`, `tests/tui_render/tui_project_picker.inc`),
`architecture/tui.md`, `docs/tui.md`, `.opencode/skills/tui/SKILL.md`, the
implementation plan/roadmap/registry, and the live receipt package at
`/Users/davidbowman/projects/screenshots/workorder5/receipts/rp002-panel-integration/`
(`receipt.md`, `provenance.txt`, `captures.log`, `driver.log`,
`logs/persisted-layout.txt`, `text/` and `screens/` captures). Re-ran focused
tests, static guards and `scripts/verify.sh quick` as recorded in §4. No push.
