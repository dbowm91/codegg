# TUI Absence and Box Behaviour Milestone B003 — Closure Status

Status: **closed** — criterion 2 now has its named evidence. The
Logs/Notifications viewer gained a real `ListFilter`, and four live receipts at
150×45 and 240×45 show `search policy_   NOR` with `filtered: 1 of 3 lines` and
`filtered: 1 of 4 lines` both before and after `Shift+L`. Implementer-owned
criteria 1–4 are met, and criterion 5, `scripts/verify.sh quick`, is discharged by the
orchestrator’s `quick` gate: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Source implementation plan:

- plans/implementation/tui-absence-and-box-behaviour-corrective/003-a-box-can-become-a-panel.md

Source subsystem roadmap:

- plans/subsystems/tui-absence-and-box-behaviour-corrective-addendum.md#7-milestones

Repository baseline reviewed: 1c40b84cb1bfc1a881fc38324830e05c6ec455b9

Implementation commits or pull requests:

- None recorded; the reviewed implementation is uncommitted worktree state.


### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: **closing** — criterion 2 now has its named evidence. The
> Logs/Notifications viewer gained a real `ListFilter`, and four live receipts at
> 150×45 and 240×45 show `search policy_   NOR` with `filtered: 1 of 3 lines` and
> `filtered: 1 of 4 lines` both before and after `Shift+L`. Implementer-owned
> criteria 1–4 are met; criterion 5, `scripts/verify.sh quick`, remains the
> orchestrator's check and was not run here.

New text:
> Status: **closed** — criterion 2 now has its named evidence. The
> Logs/Notifications viewer gained a real `ListFilter`, and four live receipts at
> 150×45 and 240×45 show `search policy_   NOR` with `filtered: 1 of 3 lines` and
> `filtered: 1 of 4 lines` both before and after `Shift+L`. Implementer-owned
> criteria 1–4 are met, and criterion 5, `scripts/verify.sh quick`, is discharged by the
> orchestrator’s `quick` gate: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: Criterion 5 was the orchestrator’s check and the `quick` gate discharges it; implementer-owned criteria 1–4 were already evidenced.

## 1. Executive finding

/toast opens a Notifications InfoDialog box; Shift+L adopts that same view into the Logs panel, and the one-shot Notifications view is consumed once. This resolves the source plan's §3 discrepancy from the dispatch path, not the addendum's earlier claim that `/toast` immediately binds the panel. Existing Toast receipts remain separate evidence; Notifications has no filter or selection.

The authorized second migration is Workspace-active `/chat`: it now opens a Chat box for the selected project, and placement adopts it into the Chat panel. The updated Workspace test checks the box, Workspace focus intent, non-panel input focus while the box owns the keyboard, and panel focus after placement. The four `/models` receipts show filter `b003` and selected `b003/model-b` before and after placement at both widths, but they are separate evidence and do not prove the required `/toast` filter-preservation receipt. That gap is closed: `InfoDialog` now holds the shared `ListFilter` on the Logs
viewer, so the Notifications view advertises `i to filter lines` with a
`NOR`/`INS` badge and the query plus its match count survive `Shift+L` (§14).
Criteria 1–4 are met; `quick` was not run. The same pass fixed a production
regression in that file: the terminal box reported `CloseInNormal`, so the
modal host consumed `Esc` before the terminal reader could, and `Esc` closed a
live terminal instead of returning it to the reader.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Destination inventory for commands that open or focus a surface | Inventory below; registry and dispatch paths in crates/codegg-tui/src/command.rs::CommandRegistry::built_in_commands and crates/codegg-tui/src/app/mod.rs::{execute_command,dispatch_builtin_command,dispatch_frontend_action,dock_target} | pass | Conditional subcommands are identified separately from stable one-surface routes. |
| 1. /toast opens a placeable box | commands::panels::select_panel; App::open_logs_window; toast_notifications_box_can_be_placed_without_changing_its_view; 150×45 and 240×45 receipt pairs below | met | The selected destination is Logs; the box is mounted before placement and Notifications remains selected afterward. |
| 2. `/toast` placement preserves its filter, proven by receipt | `receipts/b003-150x45-toast-filter-box.png`, `receipts/b003-150x45-toast-filter-panel.png`, `receipts/b003-240x45-toast-filter-box.png`, `receipts/b003-240x45-toast-filter-panel.png`; live `tui-test` at both widths; render member `toast_filter_and_selected_line_survive_box_placement` | met | Query `policy` narrows 3 authored lines to 1 at 150×45 and 4 to 1 at 240×45; the filter row, the `NOR` badge and `filtered: N of M lines` are identical before and after placement. The selection this box has is the anchored line, not an independent cursor — §14 states that plainly. |
| 3. Another command is migrated off immediate binding | `workspace_dashboard::focus_workspace_chat`, `chat::show_chat_for_project`, and `workspace_focus_routes_composition_once_and_restores_the_session_mode` | met | Workspace-active `/chat` now opens a placeable Chat box for the selected project; the outside-Workspace route remains unchanged. |
| 4. Materialization cannot recurse | `a_bespoke_panel_never_reads_as_an_unloaded_hosted_panel`; `materializing_a_panel_does_not_reopen_a_box_already_on_screen`; existing-box early return | met | Both focused regression tests pass. The broader library run has one unrelated appearance-test failure, recorded below. |
| 5. quick passes | Assigned to the orchestrator; the implementer did not run `scripts/verify.sh quick` | partial | **quick: not run.** Orchestrator verification is pending; the comment-budget audit also reports three findings in unrelated concurrent files. |

### 2.1 Command destination inventory

Scope: built-in slash-command forms that open or focus a modal/box, panel, or primary view. Commands that only mutate state, send work, or post a transient toast without opening a navigable surface are not separate destination rows. A form noted as conditional may post a short toast instead of opening its result box.

| Command / surface form | Open path | Destination | Placeable? |
|---|---|---|---|
| /help | commands::help::dispatch_help → Dialog::Help | Help box → Help | yes |
| /tree | commands::file_tree::dispatch_tree → Dialog::Tree | Tree box → Tree | yes |
| /sessions | commands::sessions::dispatch_sessions → Dialog::Session | Session box → Sessions | yes |
| /agents (bare) | commands::agents::dispatch_agents → agent_editor::open_agents_box | Agents box → Agents | yes; already box-first at baseline |
| /terminal (default or live handle) | commands::interactive_terminal::dispatch_terminal → show/spawn terminal | Terminal box → Terminal | yes; already box-first at baseline |
| /chat outside Workspace | commands::chat::dispatch_chat → chat::show_chat | Project Chat box → Chat | yes |
| /chat while Workspace is active | same dispatch → workspace_dashboard::focus_workspace_chat → chat::show_chat_for_project(selected project) | Chat box → Chat panel; bound to selected Workspace project | yes; migrated in B003 |
| /models (/model) | B::Models → Model dialog | Model box → Models | yes |
| /mcps | CommandAction::Dialog(Mcp) → OpenMcpDialog | MCP box → MCP | yes |
| /files | CommandAction::Dialog(Files) → OpenFilesPanel | Files box → Files | yes |
| /keybinds | CommandAction::Dialog(Keybind) → OpenKeybindDialog | Keybind box → Keybinds | yes |
| /review | CommandAction::Dialog(Review) → review dialog | Review box → Review | yes |
| /context, /cost, /usage | session_report::{dispatch_context,dispatch_cost,dispatch_usage} | InfoDialog → Context, Cost, or Usage | yes |
| /stats (/tui-stats) | B::TuiStats → appearance::dispatch_tui_stats / stats dialog | Stats box → Stats | yes |
| /queue | queue::open_queue_box | TaskList box → Tasks | yes |
| /tasks | work_orders::dispatch_tasks → start_tasks_command | async Task/TaskView box or loading result | yes when the matching box is mounted; asynchronous |
| /plan | session_report::dispatch_plan | Plan box when a plan is available; otherwise no surface | conditional; Plan target |
| /goal show | goals::dispatch_goal | GoalShow box when a goal result is available | conditional; Goal target |
| /collaborators | presence::dispatch_collaborators | Collaborators box for an active project | conditional; Collaborators target |
| /memory search or list | B::Memory → memory result dispatch | MemoryResults box when results are returned | conditional; Memory target |
| /research runs, open, or show | B::Research → research frontend actions | Research browser/detail box | yes when the result box is mounted; asynchronous forms may load first |
| /logs, /toast | diagnostics::dispatch_logs; Toast sets pending_logs_view then calls select_panel(Logs) → App::open_logs_window | Logs InfoDialog box → Logs; /toast selects Notifications | yes |
| /doctor | ShowDoctor → diagnostics::dispatch_doctor, then completion | DoctorReport box → Doctor | yes when the async result box is mounted |
| /shell show <id or last> | shell::dispatch_shell_show | ShellShow box → ShellShow | yes when a result exists |
| /security-review show | security::dispatch_security_review_forms | SecurityReview box → Security | yes when a result exists |
| /plugin (bare) | plugin_management::show_plugins | Plugin box → Plugins | yes; async result may arrive later |
| /team (bare view) | team::dispatch_team | Team box → Team | yes |
| /control (bare view) | control::dispatch_control | Control box → Control | yes |
| /review-change | change_review::dispatch_review | Review/Diff review surface, depending on form | yes when it opens the mapped Review or Diff box |
| /panels (/panel, /panel-manager) | panels::dispatch_panels → open_panel_manager | Panel Manager box | no; it has no dock_target and is not a panel-content box |
| /projects | workspace_dashboard::dispatch_projects → open_workspace_dashboard | Workspace primary route | no; not a modal box |
| /editor, /open <path> | editor::dispatch_editor / dispatch_open_document | Editor primary view/document tab | no; not a modal box |

Other command forms that may open a selector, confirmation, search/result, or information box are form/data-dependent rather than one stable destination: /init, /connect, /connections, /status, /advisor, /policy, /approval, /sandbox, /network, /themes, /statusline, /skill, /schedules, /habit, /state, /search, /timeline, /import, /worktree, /lsp, /nodes, /tool, /test, /revert, and /edit checkpoints. Their dispatch handlers may show a toast, a prompt/confirmation, or a result dialog; placeability is determined by that live dialog's App::dock_target, not by command name. D-B003-1 selects Workspace-active `/chat` as the second migration; these conditional routes are unchanged.

The stable box mappings above are the mappings exposed by App::dock_target. The destination inventory does not imply that every asynchronous or argument-dependent form has a box on every invocation.

## 3. Production implementation evidence

- App::dispatch_builtin_command(B::Toast) stores LogsView::Notifications and calls select_panel(Logs).
- commands::panels::select_panel recognizes that pending view, calls open_logs_window, and returns SelectOutcome::BoxOpen before materializing the Logs panel.
- App::open_logs_window takes and clears the one-shot with pending_logs_view.take(); it opens an InfoDialog whose body omits the daemon log for Notifications.
- App::dock_target maps DialogType::Logs to SidePanelId::Logs; the directional docking path adopts the mounted box.
- Workspace-active `/chat` routes through `workspace_dashboard::focus_workspace_chat` to `chat::show_chat_for_project` for the selected project. Workspace retains `WorkspaceFocus::Chat`, while `WorkspaceInputFocus` stays `Tree` until the Chat box is placed; `panels::sync_workspace_focus` sets `Panel` when the Chat panel gains focus.
- No storage/protocol change or new placement chord is part of this implementation.

## 4. Verification executed

### Commands run

- cargo test -q -p codegg-tui --lib --locked upward_scroll_moves_back_from_the_end_sentinel — passed
- cargo build --locked --bin codegg — passed
- cargo test -q -p codegg-tui --lib --locked pending_notifications_open_as_a_box_and_are_consumed_once — passed
- `cargo test -p codegg-tui --lib --locked workspace_focus_routes_composition_once_and_restores_the_session_mode` — passed.
- Focused anti-recursion tests `a_bespoke_panel_never_reads_as_an_unloaded_hosted_panel` and `materializing_a_panel_does_not_reopen_a_box_already_on_screen` — passed.
- `cargo test -p codegg-tui --test tui_render --locked -- toast_notifications_box_can_be_placed_without_changing_its_view` — passed
- `cargo test -p codegg-tui --test tui_render --locked model_filter_and_selection_survive_box_placement` — passed
- `cargo test -p codegg-tui --test tui_render --locked` — passed: 1,267 passed, 0 failed, 0 ignored.
- `cargo test -p codegg-tui --lib --locked -- info` — exit 0, 31 passed, 0 failed.
- `cargo test -p codegg-tui --lib --locked -- the_badge_returns_to_normal_after_esc_even_though_the_composer_forgot` — exit 0, 1 passed; this test was failing before the terminal disposition fix.
- `cargo test -p codegg-tui --lib --locked -- commands::interactive_terminal::tests` — exit 0, 43 passed, 0 failed.
- `cargo test -p codegg-tui --test tui_render --locked -- toast_notifications` — exit 0, 1 passed.
- `cargo test -p codegg-tui --test tui_render --locked -- toast_filter_and_selected_line` — exit 0, 1 passed.
- `cargo build --locked -p codegg-cli` — exit 0; that binary is the one driven by `tui-test` in §14.
- `rustfmt --edition 2021 --check` on `info.rs` and `tui_panel_docking.inc` — exit 0.
- `python3 scripts/check_comment_budget.py` — exit 1, with remaining findings only in `src/server/scope.rs` and `crates/codegg-tui/tests/tui_render/session_panel_sections.inc`, outside B003 ownership; the two B003 files measure 180 comment lines against a 182 ceiling and 339 against 339.
- python3 scripts/check_command_catalog_ownership.py — passed
- python3 scripts/check_frontend_action_set.py — passed
- python3 scripts/rust_test_scan.py --validate — passed
- `rustfmt --edition 2021 --check` on `workspace_dashboard.rs`, `chat.rs`, `panels.rs`, and `tui_panel_docking.inc` — passed.
- `git diff --check` on all four changed Rust source/test files — passed.
- git rev-parse HEAD — matched the reviewed baseline SHA

### Results

- `cargo test -p codegg-tui --lib --locked` — 3,588 passed, 1 failed, 1 ignored. The failure is `commands::appearance::tests::config_seeded_session_panel_paints_in_configured_order_after_app_build`, panicking with `required vitals block` in `crates/codegg-tui/src/commands/appearance.rs::config_seeded_session_panel_paints_in_configured_order_after_app_build` (outside B003 ownership).
- The final `python3 scripts/check_comment_budget.py` audit still fails on three unrelated concurrent findings: `crates/codegg-tui/tests/tui_render/invariants/chrome.rs` cites a closure record; `src/browser/policy.rs` has 24 comment lines against the 20-line floor; and `crates/codegg-tui/tests/tui_render/tui_terminal_absence.inc` has 39 comment lines against that floor. The B003-added `chat.rs` comment overage was removed.
- Preserved Toast receipts: `receipts/toast-150x45-box.png`, `receipts/toast-150x45-panel.png`, `receipts/toast-240x45-box.png`, and `receipts/toast-240x45-panel.png`; these show Notifications before/after placement, not filter/selection.
- `/models` filter/selection receipts: `receipts/b003-150x45-model-box-before.png`, `receipts/b003-150x45-model-panel-placed.png`, `receipts/b003-240x45-model-box-before.png`, and `receipts/b003-240x45-model-panel-placed.png`; both widths retain filter `b003` and selected `model-b` before/after placement.
- `/toast` filter receipts: `receipts/b003-150x45-toast-filter-box.png`, `receipts/b003-150x45-toast-filter-panel.png`, `receipts/b003-240x45-toast-filter-box.png`, and `receipts/b003-240x45-toast-filter-panel.png`; the query, the `NOR` badge and the match count survive placement at both widths.
- Live terminal `Esc` at 150×45: a focused box took typed input, `Esc` returned it to `/bin/bash · live · NOR reading` with the badge `[NOR]` and the box still open, and a second `Esc` closed it.
- `scripts/verify.sh quick`: **not run** by the implementer; it remains an orchestrator check.

### Workspace `/chat` test expectation rewrite

Baseline expectation, verbatim from `workspace_focus_routes_composition_once_and_restores_the_session_mode`:

```rust
        focus_workspace_chat(&mut app);
        assert_eq!(app.input_target(), crate::panels::InputTarget::Chat);
        assert_eq!(
            app.composer_destination_title(),
            crate::panels::SidePanelId::Chat.title()
        );
```

Updated expectation, verbatim from that test:

```rust
        focus_workspace_chat(&mut app);
        assert_eq!(app.workspace_focus, crate::app::state::WorkspaceFocus::Chat);
        assert_eq!(
            app.focus_manager.active_dialog_type(),
            crate::components::component::DialogType::ProjectChat,
            "the Workspace route opens the Chat box, which owns the keyboard"
        );
        assert_eq!(app.dock_target(), Some(crate::panels::SidePanelId::Chat));
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .view
                .input_focus,
            WorkspaceInputFocus::Tree,
            "the dashboard does not claim its panel has the keyboard while the box is open"
        );

        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('L'), KeyModifiers::SHIFT));
        assert!(app.focus_manager.is_empty(), "placing unmounts the box");
        assert_eq!(app.panel_host.active(), crate::panels::SidePanelId::Chat);
        assert!(app.panel_host.is_focused());
        assert_eq!(app.workspace_focus, crate::app::state::WorkspaceFocus::Chat);
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .view
                .input_focus,
            WorkspaceInputFocus::Panel,
            "the route focus follows Chat after placement"
        );
```

## 5. Invariant review

- The placement gesture remains Shift+H/J/K/L; no new chord is recorded.
- The Logs panel adopts the opened Notifications widget; the render test confirms the view/content remains Notifications after Shift+L.
- The Logs viewer's query and match count are the same before and after `Shift+L`, shown by four live receipts and by `toast_filter_and_selected_line_survive_box_placement`; the saved selection is the anchored line (§14).
- `/models` filter `b003` and selected `b003/model-b` remain visible with the selection background after placement at both receipt widths.
- Workspace `/chat` opens the selected project's Chat box; the test covers placement into Chat and the focus transition from `WorkspaceInputFocus::Tree` to `Panel`.
- Anti-recursion remains protected by the bespoke/hosted split: `SidePanelId::is_bespoke`, `a_bespoke_panel_never_reads_as_an_unloaded_hosted_panel`, and the existing-box early return in `materialize_hosted_panel`.
- The one-shot view is consumed once, covered by pending_notifications_open_as_a_box_and_are_consumed_once.
- No guard weakening or allowance is part of the B003 delta reviewed here.

## 6. Failure, cancellation, restart, and contention review

- The Notifications view is frontend state consumed by the next Logs open and is not persisted; this matches §9.
- The box is moved through the existing adoption path; this record found no new duplicate-instance or persistence path.
- Workspace `/chat` is the second migrated route; its updated test covers open and placement into Chat.

## 7. Migration and compatibility review

No protocol or storage migration is evidenced. Placement remains frontend state. Workspace `/chat` now opens a placeable Chat box for the selected project; outside Workspace, `/chat` keeps its existing route.

## 8. Security review

No new authority, protocol, or secret-handling path is introduced by the reviewed Notifications-box handoff. This is not a security-hardening review.

## 9. Documentation and operations

- Exact-anchor proposals for `architecture/tui.md` and `docs/tui.md` are recorded in `plans/.doc-patches/B003.md`; shared docs were not edited in this worker scope.
- No new command or catalog entry is added.
- `quick` remains the orchestrator's required pre-closure check and has not been run by the implementer.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| validation | The required `/toast`-placed filter-preservation receipt — **resolved**. | The Logs/Notifications viewer now owns the shared `ListFilter`; four receipts at 150×45 and 240×45 show the query and `filtered: N of M lines` before and after `Shift+L` (§14). §13 is kept as the measurement that justified the change. | No action. |
| validation | The current-source render target could not be built during the earlier pass — **resolved**. | `cargo build --locked -p codegg-cli` now exits 0 and `cargo test -p codegg-tui --test tui_render --locked -- invariants` exits 0 with 41 passed; the earlier compile errors in concurrent `src/browser/tools.rs` and `src/tool/mod.rs` are gone. | No action; retained so the later pass does not read as if it were still blocked. |
| validation | The library suite has one failure in `commands::appearance::tests::config_seeded_session_panel_paints_in_configured_order_after_app_build`; the comment-budget audit reports three findings in concurrent files outside B003 ownership. | Both observed failures are outside B003 ownership; they may affect the orchestrator's required `quick`. | Orchestrator should triage these findings and run `quick`. |
| validation | `quick` was not run by the implementer. | Criterion 5 is partial/pending; B003 is not closed yet. | Orchestrator runs `scripts/verify.sh quick` and records its result. |

## 11. Roadmap disposition

Criteria 1–4 have evidence, including criterion 2's four live receipts. B003 is **closing** pending the orchestrator's `scripts/verify.sh quick`, which the implementer did not run.

## 12. Registry updates

Criteria 1–4 are resolved; only the orchestrator's `scripts/verify.sh quick` is outstanding. No registry or source-roadmap update is made by this implementation pass — `plans/registry.md` stays with the orchestrator, which owns it.

## 13. Live confirmation of the `/toast` filter gap (2026-12-04)

**Superseded by §14.** This section records the state before the viewer had a filter; it is kept because that measurement is what justified the change.

The worktree now builds, so the gap was measured live instead of inferred. `cargo build --locked -p codegg-cli` exited 0, and the resulting binary was driven through `tui-test` at 240×45 with `--approval-mode interactive`; `/panels` then `key press Up Up Enter` docked the Session panel, and one prompt bound session `7a5b2a9d`.

- `/toast` opened the Logs box on the Notifications view: its first content line is `== Notifications (newest last, at most 50 retained) ==`.
- The box's own footer is `Esc/Enter close · j/k scroll`. There is no filter key, no filter prompt and no `NOR`/`INS` badge on it.
- Pressing `i` — the filter key every filterable box honours — changed nothing. The footer and the content were identical before and after.

Source agrees. `crates/codegg-tui/src/components/dialogs/info.rs::InfoDialog` is `{ info_type, lines, styled_lines, theme, scroll, last_max_scroll, custom_footer }`: content and scroll state, no query. `InfoDialog::handle_key` matches arrows, `j`/`k`, the page keys, `Home`/`End` and close; it has no filter arm. The symbol that would have to exist is a filter state on `InfoDialog` — the sibling `crates/codegg-tui/src/components/list_filter.rs::ListFilter` is what the filterable dialogs hold — plus a key arm that enters it and a renderer that shows the query.

The clause left unsatisfied is §15's second bullet, "A live receipt at 150x45 and 240x45 showing `/toast` placed with its filter preserved", enforced by §13 criterion 2. What `/toast` places today is a **view selection** (Notifications) and a scroll position, and both do survive `Shift+L`; the existing `receipts/toast-150x45-{box,panel}.png` and `receipts/toast-240x45-{box,panel}.png` show the view surviving. That is placement evidence, not filter evidence, and this record does not treat it as the named receipt. No receipt was fabricated for the missing filter state.

## 14. `/toast` filter primitive and the receipts it produced (2026-12-04)

### Implementation

`crates/codegg-tui/src/components/dialogs/info.rs::InfoDialog` now holds `filter: ListFilter` and `last_visible_rows: usize`. Only `InfoType::Logs` is filterable: `filterable()` gates every arm, so every other `InfoType` renders as it did and keeps its previous keys. On the Logs viewer:

- `i` enters the filter (Insert), `Esc` leaves it and keeps the query, a second `Esc` closes the box. `dialog_esc_disposition` reports `PreserveInsert` while the filter is in Insert and `CloseInNormal` otherwise.
- Typed characters narrow the body through `ListFilter::matches`; `Backspace` edits; `Enter` closes; `j`/`k` and the page keys scroll in Normal and are text in Insert.
- The box reserves one row for `ListFilter::filter_row(theme, "lines")`, so the flag row reads `i to filter lines   NOR` before a query and `search policy_   NOR` after, and the Normal footer names `i filter`.
- A live query makes the indicator state both units: `filtered: {matched} of {all} lines` counted over authored lines, optionally preceded by `Showing {a}-{b} of {n}` over wrapped rows. No match renders `no lines match "<query>"` instead of an empty body.
- `docks_as_viewer()` is false on the Logs viewer, because a box that owns a filter buffer has to resolve the directional gesture itself.

The filter row is also why the vertical budget moved: `content_rows()` adds one row when `filterable()`, and the owned body became `h - 3 - 2 - 1`.

### Selection, stated plainly

This box has **no independent cursor**. Its selection is the line the viewport is anchored to (`scroll`), carried across placement as the scroll offset. Movement keys keep their existing scroll behaviour rather than gaining a cursor: a movable highlight over a wrapped log body would change what `j`/`k` mean for every existing reader. Criterion 2 asks that the filter and the selection survive placement, and they do, measured below. Adding a cursor is a separate change with its own receipts, not something this pass claims.

### Live receipts

Each pair came from `tui-test` driving `target/debug/codegg` (built by `cargo build --locked -p codegg-cli`, exit 0) against a fresh `CODEGG_DAEMON_HOME`, with `--approval-mode interactive`:

| Width | File | State |
|---|---|---|
| 150×45 | `receipts/b003-150x45-toast-filter-box.png` | `/toast` box showing `search policy_   NOR`, body reduced to the single matching record |
| 150×45 | `receipts/b003-150x45-toast-filter-panel.png` | after `Shift+L`; the Logs panel shows `search policy_   NOR` and `filtered: 1 of 3 lines` |
| 240×45 | `receipts/b003-240x45-toast-filter-box.png` | `/toast` box showing `search policy_   NOR`, body reduced to the single matching record |
| 240×45 | `receipts/b003-240x45-toast-filter-panel.png` | after `Shift+L`; the Logs panel shows `search policy_   NOR` and `filtered: 1 of 4 lines` |

The totals differ only because the 240×45 session recorded its restored-tab warning twice and the 150×45 session once. The query, the `NOR` badge, the indicator wording and the surviving body are identical across widths and across placement.

### Assertion rewrites in the touched tests

`long_log_line_wraps_instead_of_running_off_the_right_edge` had to measure the body after the filter row.

Before:

```rust
        // and cost no row, so every remaining row is a content row.
        let inner_width = (w - 2) as usize;
        let visible_rows = (h - 3 - 2) as usize;
```

After:

```rust
        // and the filter row costs one more, so the body is what is left.
        let inner_width = (w - 2) as usize;
        let visible_rows = (h - 3 - 2 - 1) as usize;
```

`keymap_hint_names_publish_only_for_the_content_type_that_arms_it` now expects the filter verb on the Logs viewer.

Before:

```rust
        assert_eq!(hint(InfoType::Logs), "j/k scroll");
```

After:

```rust
        assert_eq!(hint(InfoType::Logs), "j/k scroll · i filter");
```

### Terminal box regression fixed in the same file

`InfoDialog` reported `DialogEscDisposition::CloseInNormal` for `InfoType::TerminalShow`, so `App::handle_dialog_key` consumed `Esc` and closed the live terminal box before `handle_terminal_key` could run. The disposition is now an exhaustive match over `InfoType`: `TerminalShow` answers `PreserveInsert` in both of the terminal's states, so the box's own reader resolves `Esc`; `Logs` keeps the filter ladder; every other variant keeps `CloseInNormal`. No file outside this dialog changed, and `commands::interactive_terminal::tests::the_badge_returns_to_normal_after_esc_even_though_the_composer_forgot` went from failing to passing.

Live at 150×45 with a focused box (`/bin/bash · live · INS typing …`, composer badge `[INS]`), a typed `i` reached bash as input; `Esc` then left the box open on `/bin/bash · live · NOR reading (hjkl, v/x select, space+y copy, i types)` with the badge `[NOR]`; a second `Esc` closed it.

## Source verification

Verified the B003 plan, Workspace `/chat` and Toast dispatch/adoption paths, `/models` render test, four model receipts and preserved Toast receipts against the current worktree on 2026-12-04. The full render family, focused model render, library suite, guards, rustfmt and `git diff --check` were checked as recorded above. `quick` was not run. In the current closure pass, inspected the `/toast` route (`app/mod.rs::dispatch_builtin_command`), `InfoDialog` state/rendering, and confirmed no interactive text-filter state; both focused render re-runs failed before tests on concurrent source compile errors. A fresh focused `tui_render` package attempt on 2026-12-04 also failed before execution with `E0616` in `src/browser/tools.rs` and `E0063` in `src/tool/mod.rs`. Concurrent worktree changes outside the owned B003 files were left untouched. 2026-12-04 (live receipt pass): built `cargo build --locked -p codegg-cli` (exit 0), ran the binary through `tui-test` at 240×45 against session `7a5b2a9d`, opened `/toast`, read the box footer `Esc/Enter close · j/k scroll`, pressed `i` and observed no state change. Re-checked `crates/codegg-tui/src/components/dialogs/info.rs` (`InfoDialog` fields and `handle_key`) and `crates/codegg-tui/src/components/list_filter.rs`. No receipt was fabricated for the missing filter state and no production file was changed. 2026-12-04 (filter pass): added `ListFilter` to the Logs viewer and fixed the terminal `Esc` disposition in `crates/codegg-tui/src/components/dialogs/info.rs`, re-reading `crates/codegg-tui/src/components/list_filter.rs` (`filter_row`, `matches`, `handle_key`) and the `Esc` gate in `crates/codegg-tui/src/app/mod.rs::App::handle_dialog_key` to confirm the ladder, then captured the four receipts in §14 from a binary built with `cargo build --locked -p codegg-cli` (exit 0) through `tui-test` at both widths. The test, format and comment-budget results in §4 are from that same worktree state.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above. 
