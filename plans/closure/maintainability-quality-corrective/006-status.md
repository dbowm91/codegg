# Maintainability and Quality Milestone 006 — Closure Status

Status: closed

Source implementation plan:

- `plans/implementation/maintainability-quality-corrective/006-dialog-type-single-source-map.md`

Source subsystem roadmap:

- `plans/subsystems/maintainability-quality-corrective-addendum.md#milestone-6--dialog-identity-single-source-map`

Repository baseline reviewed: `b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde`

Implementation baseline: `4175d8fbe`

Implementation commit:

- `b5f42b060` — refactor(tui): centralize dialog identity and dock mapping

## 1. Executive finding

M006 is closed. `crates/codegg-tui/src/dialog_map.rs` now holds one 59-row `dialog_map!` table; the macro expands it into `From<DialogType> for Dialog`, `From<Dialog> for DialogType`, `DialogType::dock_target`, and a test-only `ALL` inventory. The two hand-written conversions and the incomplete 54-case round-trip test were removed from `components/component.rs`, and `App::dock_target` now delegates to `DialogType::dock_target` instead of carrying its own match arms.

The refactor preserves every intentional non-bijection: `DialogType::Help` constructs `Dialog::Help(HelpRoute::Command)`; converting `Dialog::Help(HelpRoute::Chord)` to identity yields `DialogType::Help` and round-trips to the non-copying Command box; `DialogType::Agent` remains `Dialog::AgentsInfo` while `DialogType::Agents` remains `Dialog::Agents`, both docking to `SidePanelId::Agents`; `Control` and `Team` dock to distinct panels; `Queue` and the other 27 non-dockable identities return `None` and never default to a panel.

Net test count moved +7 (19,651 → 19,658): 6 new `dialog_map::tests`, 1 new focus-stack test, and 1 new App-level panel-mount test replace the retired incomplete round-trip test. Focused mapping, focus, panel, and `tui_render` tests pass; the TUI library suite remains at its pre-existing baseline of 3,952 passed, 3 known failures, and 1 ignored; `scripts/verify.sh quick` and `cargo fmt --all -- --check` pass. No wire, storage, configuration, authorization, command-catalog, or docking-target change occurred; no ADR was required. `scripts/verify.sh scoped`, `scripts/verify.sh full`, hosted CI, and push were not run under workorder 3's local quick-iteration rule.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| One authoritative mapping source drives conversions and dock metadata | `dialog_map!` in `crates/codegg-tui/src/dialog_map.rs`; generated `From` impls and `DialogType::dock_target`; `App::dock_target` delegates at `crates/codegg-tui/src/app/mod.rs` | pass | Hand-written arms removed from `components/component.rs` and `app/mod.rs`; table is in `DialogType` declaration order |
| Preserve distinct payload-bearing, report, management, and modal identities | `Help` row constructs `Dialog::Help(HelpRoute::Command)`; `Agent` ↔ `AgentsInfo`; `Agents` ↔ `Agents`; `Control`/`Team` distinct; `Queue` non-docking | pass | Covered by `help_identity_drops_the_chord_route_to_the_non_copying_default`, `agent_report_and_agents_manager_keep_their_own_identities`, `control_and_team_keep_distinct_panels`, and `queue_and_other_non_dockable_identities_have_no_panel` |
| Every live Dialog and DialogType variant remains accounted for | 59 rows; compiler exhaustiveness on both generated conversion matches and the dock match; `ALL` inventory; explicit `Dialog::is_open` list kept in `app/types.rs` | pass | `check_command_argument_contract.py` parsed 67 regions including `Dialog::is_open`; `every_dialog_identity_round_trips_through_its_default_box` iterates `ALL` |
| Focus identity and optional dock target behavior remain stable | `components/component/focus.rs` 10 tests passed; `commands/panels.rs` 6 tests passed; `tui_render` 126 passed | pass | New `active_dialog_type_follows_the_stack_for_distinct_panel_identities` and `control_and_team_mount_their_own_docking_panels` |
| No duplicate mapping list remains without a documented reason | Hand-written conversions and dock match removed; only `Dialog::is_open` (open-state predicate) and `InfoDialog::dialog_type_for_info_type` (info-kind lookup) remain separate concerns | pass | `Dialog::is_open` stays explicit and guarded because the argument-contract guard parses that list |
| Docs, skills, budgets, and guards reflect the landed source | `architecture/tui.md`, `.opencode/skills/tui/SKILL.md`, `architecture/overview.md`, `docs/comment-budget.toml`, `docs/test-portfolio.toml` | pass | `tui.md` and the TUI skill now name `crates/codegg-tui/src/dialog_map.rs` and `DialogType::dock_target`; source-verification notes dated 2026-12-18 |
| No regression in TUI behavior or workspace contracts | Focused mapping/focus/panel tests, `tui_render` 126, TUI lib 3,952 pass/3 known baseline failures/1 ignored, quick and fmt pass | pass within recorded scope | Scoped/full/hosted CI/push skipped per local iteration rule; no persistence, protocol, or authorization change |

## 3. Production implementation evidence

### Generated mapping surface

`dialog_map!` takes one row per identity, `Variant: Pattern => Construction => Dock`, and emits four items:

- `impl DialogType { pub(crate) fn dock_target(&self) -> Option<SidePanelId> }` — exhaustive match over `DialogType`;
- `impl From<DialogType> for Dialog` — exhaustive match constructing the default presentation box;
- `impl From<Dialog> for DialogType` — exhaustive match projecting the box back to focus identity;
- `#[cfg(test)] const ALL: &[DialogType]` — every identity for table-driven tests.

The module lives at the TUI crate root so importing `DialogType`, `Dialog`, and `SidePanelId` does not invert the `components`/`panels` layering. `App::dock_target` delegates as `self.focus_manager.active_dialog_type().dock_target()`. `DialogType` and `Dialog` remain separate public enums.

### Complete variant-to-construction-to-identity-to-dock matrix

Rows are in `DialogType` declaration order. The reverse conversion is the same variant name for every row except `Help`, `Agent`, and `Agents`, which are described after the table.

| Identity (`DialogType`) | `Dialog` construction | Dock target |
|---|---|---|
| `Share` | `Dialog::Share` | `None` |
| `Model` | `Dialog::Model` | `Some(SidePanelId::Models)` |
| `Agent` | `Dialog::AgentsInfo` | `Some(SidePanelId::Agents)` |
| `Session` | `Dialog::Session` | `Some(SidePanelId::Sessions)` |
| `Help` | `Dialog::Help(HelpRoute::Command)` | `Some(SidePanelId::Help)` |
| `Tree` | `Dialog::Tree` | `Some(SidePanelId::Tree)` |
| `Files` | `Dialog::Files` | `Some(SidePanelId::Files)` |
| `Theme` | `Dialog::Theme` | `Some(SidePanelId::Themes)` |
| `Permission` | `Dialog::Permission` | `None` |
| `PanelManager` | `Dialog::PanelManager` | `None` |
| `Mcp` | `Dialog::Mcp` | `Some(SidePanelId::Mcp)` |
| `Question` | `Dialog::Question` | `None` |
| `Diff` | `Dialog::Diff` | `Some(SidePanelId::Diff)` |
| `Import` | `Dialog::Import` | `None` |
| `Template` | `Dialog::Template` | `None` |
| `Connect` | `Dialog::Connect` | `None` |
| `ConnectionSelection` | `Dialog::ConnectionSelection` | `None` |
| `Keybind` | `Dialog::Keybind` | `Some(SidePanelId::Keybinds)` |
| `Context` | `Dialog::Context` | `Some(SidePanelId::Context)` |
| `Cost` | `Dialog::Cost` | `Some(SidePanelId::Cost)` |
| `Usage` | `Dialog::Usage` | `Some(SidePanelId::Usage)` |
| `Stats` | `Dialog::Stats` | `Some(SidePanelId::Stats)` |
| `Goto` | `Dialog::Goto` | `None` |
| `Plan` | `Dialog::Plan` | `Some(SidePanelId::Plan)` |
| `Review` | `Dialog::Review` | `Some(SidePanelId::Review)` |
| `Confirm` | `Dialog::Confirm` | `None` |
| `ProjectAgentTrust` | `Dialog::ProjectAgentTrust` | `None` |
| `ResearchBrowser` | `Dialog::ResearchBrowser` | `Some(SidePanelId::Research)` |
| `SecurityReview` | `Dialog::SecurityReview` | `Some(SidePanelId::Security)` |
| `SourcePreview` | `Dialog::SourcePreview` | `None` |
| `ShellShow` | `Dialog::ShellShow` | `Some(SidePanelId::ShellShow)` |
| `Terminal` | `Dialog::Terminal` | `Some(SidePanelId::Terminal)` |
| `TaskList` | `Dialog::TaskList` | `Some(SidePanelId::Tasks)` |
| `GoalShow` | `Dialog::GoalShow` | `Some(SidePanelId::Goal)` |
| `MemoryResults` | `Dialog::MemoryResults` | `Some(SidePanelId::Memory)` |
| `DoctorReport` | `Dialog::DoctorReport` | `Some(SidePanelId::Doctor)` |
| `Logs` | `Dialog::Logs` | `Some(SidePanelId::Logs)` |
| `Plugin` | `Dialog::Plugin` | `Some(SidePanelId::Plugins)` |
| `RunDetail` | `Dialog::RunDetail` | `None` |
| `TestRunHistory` | `Dialog::TestRunHistory` | `None` |
| `JobDetail` | `Dialog::JobDetail` | `None` |
| `Collaborators` | `Dialog::Collaborators` | `Some(SidePanelId::Collaborators)` |
| `ProjectChat` | `Dialog::ProjectChat` | `Some(SidePanelId::Chat)` |
| `Team` | `Dialog::Team` | `Some(SidePanelId::Team)` |
| `Control` | `Dialog::Control` | `Some(SidePanelId::Control)` |
| `TeamTokenSecret` | `Dialog::TeamTokenSecret` | `None` |
| `ProjectPicker` | `Dialog::ProjectPicker` | `None` |
| `WorktreePicker` | `Dialog::WorktreePicker` | `None` |
| `TaskSchedule` | `Dialog::TaskSchedule` | `None` |
| `TaskView` | `Dialog::TaskView` | `Some(SidePanelId::TaskView)` |
| `TriggerSecret` | `Dialog::TriggerSecret` | `None` |
| `WorkspaceDashboard` | `Dialog::WorkspaceDashboard` | `None` |
| `PolicySelector` | `Dialog::PolicySelector` | `None` |
| `Queue` | `Dialog::Queue` | `None` |
| `StatusLine` | `Dialog::StatusLine` | `None` |
| `Snippets` | `Dialog::Snippets` | `None` |
| `SessionPanelSections` | `Dialog::SessionPanelSections` | `None` |
| `Agents` | `Dialog::Agents` | `Some(SidePanelId::Agents)` |
| `None` | `Dialog::None` | `None` |

### Intentional non-bijective and special cases

- `DialogType::Help` constructs `Dialog::Help(HelpRoute::Command)`; `DialogType::Help.dock_target()` is `Some(SidePanelId::Help)`.
- `Dialog::Help(_)` converts to `DialogType::Help`. A `HelpRoute::Chord` request therefore loses its route on identity projection; converting the identity back constructs `Dialog::Help(HelpRoute::Command)`. Both the loss and the non-copying default are asserted.
- `DialogType::Agent` converts to `Dialog::AgentsInfo` and back, docking to `Some(SidePanelId::Agents)`; `DialogType::Agents` converts to `Dialog::Agents` and back, also docking to `Some(SidePanelId::Agents)`. The report identity and management surface remain distinct enum values.
- `DialogType::Control` and `DialogType::Team` dock to `SidePanelId::Control` and `SidePanelId::Team` respectively and stay distinct identities.
- `DialogType::Queue` docks to `None` (modal, no panel hosts it); the other 26 non-dockable identities also map to `None`.
- `InfoDialog::dialog_type_for_info_type` in `components/dialogs/info.rs` remains the info-kind-to-identity lookup used by `open_info_dialog`; it feeds `DialogType` values rather than duplicating `Dialog` construction.

### Tests added and retired

| Test | Location | Purpose |
|---|---|---|
| `every_dialog_identity_round_trips_through_its_default_box` | `dialog_map::tests` | Every `ALL` identity round-trips through `From<DialogType> for Dialog` then `From<Dialog> for DialogType` |
| `help_identity_drops_the_chord_route_to_the_non_copying_default` | `dialog_map::tests` | Chord route projects to bare Help and returns to Command; bare Help constructs Command |
| `agent_report_and_agents_manager_keep_their_own_identities` | `dialog_map::tests` | `Agent`/`AgentsInfo` and `Agents`/`Agents` stay distinct and both dock to Agents |
| `control_and_team_keep_distinct_panels` | `dialog_map::tests` | Control and Team axes stay separate identities and join the correct box |
| `queue_and_other_non_dockable_identities_have_no_panel` | `dialog_map::tests` | Queue, Confirm, Permission, PanelManager, Goto, WorkspaceDashboard, and None return `None` |
| `every_dock_target_names_a_registered_panel` | `dialog_map::tests` | Every `Some` target is a member of `SidePanelId::ALL` |
| `active_dialog_type_follows_the_stack_for_distinct_panel_identities` | `components/component/focus.rs` | Focus stack reports Control → Team → Queue as the active identity and restores the previous identity on pop |
| `control_and_team_mount_their_own_docking_panels` | `commands/panels.rs` | Opening Control, Team, and Context via `open_info_dialog` mounts and reports each expected `dock_target` |
| `dialog_discriminators_round_trip_exhaustively` (retired) | `components/component.rs` | Replaced by the table-driven certainty above; its 54 cases missed five variants |

Net test count: +8 added, −1 retired = +7 (19,651 → 19,658).

### Guard and manifest follow-through

| Surface | Change | Result |
|---|---|---|
| `scripts/check_command_argument_contract.py` | No code change; parses `Dialog::is_open` in `app/types.rs` with every variant arm | pass (67 regions) |
| New static guard for the map | Not added; both generated matches are compiler-exhaustive over their enums and `ALL` round-trip covers every row | no guard needed |
| `docs/comment-budget.toml` | Banked via `python3 scripts/check_comment_budget.py --bank` after condensing `components/component.rs` and `components/component/focus.rs` comments and adjusting the `app/mod.rs`, `commands/panels.rs`, and `components/dialogs/queue.rs` entries | pass |
| `docs/test-portfolio.toml` | Banked via `python3 scripts/check_test_portfolio.py --bank --reason "M006 adds 8 mapping, focus, and panel tests and retires 1 incomplete round-trip test"` | pass; ceiling 19,651 → 19,658 |
| `architecture/tui.md` and `.opencode/skills/tui/SKILL.md` | Updated together for the map location and `DialogType::dock_target` delegation | both updated with 2026-12-18 verification |
| `architecture/overview.md` | Test-functions row 19,651 → 19,658 (`crates/` 9,881 → 9,888); other counts re-measured and matched | pass |

## 4. Verification executed

### Commands run

```bash
cargo check -p codegg-tui
cargo fmt --all -- --check
cargo test -p codegg-tui --lib dialog_map::tests
cargo test -p codegg-tui --lib components::component::focus::tests
cargo test -p codegg-tui --lib commands::panels::tests
cargo test -p codegg-tui --lib
cargo test -q -p codegg-tui --test tui_render -- tui_render
scripts/verify.sh quick
python3 scripts/check_command_argument_contract.py
python3 scripts/check_comment_budget.py
python3 scripts/check_test_portfolio.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
python3 scripts/audit_legibility.py --check
python3 scripts/check_doc_budget.py
python3 scripts/check_first_party_skills.py
python3 scripts/check_tui_editor_doc_drift.py
python3 scripts/check_test_ownership.py
python3 scripts/check_tui_dependency_direction.py
git diff --check
```

### Results

| Command | Result |
|---|---|
| `cargo check -p codegg-tui` | exit 0 |
| `cargo fmt --all -- --check` | exit 0 |
| `cargo test -p codegg-tui --lib dialog_map::tests` | 6 passed, 0 failed |
| `cargo test -p codegg-tui --lib components::component::focus::tests` | 10 passed, 0 failed |
| `cargo test -p codegg-tui --lib commands::panels::tests` | 6 passed, 0 failed |
| `cargo test -p codegg-tui --lib` | 3,952 passed, 3 failed, 1 ignored — all 3 failures are the known pre-existing baseline `async_cmd_tests::attach_mode_with_a_remote_channel_still_uses_the_remote_input_path`, `async_cmd_tests::socket_daemon_mode_never_takes_the_remote_input_path`, and `command_route::command_route_tests::a_frontend_effect_is_dispatched_from_the_declared_action` |
| `cargo test -q -p codegg-tui --test tui_render -- tui_render` | 126 passed, 0 failed |
| `scripts/verify.sh quick` | passed |
| Guards listed above | all passed; comment and test-portfolio guards passed after their sanctioned `--bank` runs |
| `git diff --check` | clean |
| `scripts/verify.sh scoped` | not run — local quick-iteration rule; scoped selection widens through changed doc/architecture paths |
| `scripts/verify.sh full`, hosted CI, push | not run per workorder 3 local-only rule |

Budget writers were used only in their sanctioned direction: `check_comment_budget.py --bank` recorded 1,665 files / 143,989 comment lines / 1,287,642 words / ratio 0.1243 with the `components/component.rs` ceiling lowered 79 → 24 (ratio 0.2165 → 0.151), and `check_test_portfolio.py --bank` raised the banked ceiling by the 7-test net increase.

## 5. Invariant review

- **HelpRoute retention.** `DialogType::Help` constructs `Dialog::Help(HelpRoute::Command)`. `Dialog::Help(HelpRoute::Chord)` still carries its route while it is a `Dialog`; projecting it to focus identity gives `DialogType::Help`, and the round trip returns the documented non-copying Command box. No other constructor fabricates or discards request data.
- **Report vs management identity.** `DialogType::Agent` ↔ `Dialog::AgentsInfo` and `DialogType::Agents` ↔ `Dialog::Agents` remain distinct values, and both dock to `SidePanelId::Agents`.
- **Control, Team, and Queue.** Control and Team remain distinct identities with distinct panels; Queue remains modal with `None` dock target, as do PanelManager, Permission, Confirm, and the other non-dockable identities.
- **All variants accounted.** Both generated conversions and the dock match are compiler-exhaustive over their source enums; the `ALL` round-trip test covers all 59 rows; `Dialog::is_open` remains an explicit per-variant list and its guard passes.
- **Live widget and docking state.** M006 did not touch `push_dialog`, `close_dialog`, `FocusManager` stack mechanics, or panel ownership; the new App-level test mounts Control and Team panels through the existing `open_info_dialog` path and existing panel/dock tests still pass.
- **Focus stack identity.** `active_dialog_type_follows_the_stack_for_distinct_panel_identities` verifies push/pop across Control, Team, and Queue; `Dialog::is_open` and active-dialog reporting continue to read the live stack.

## 6. Failure and recovery review

- **Unknown or non-dockable identities.** `dock_target` has no wildcard and no default arm: a non-dockable identity returns `None` explicitly, and `every_dock_target_names_a_registered_panel` proves every `Some` value is a registered panel. This preserves the fail-closed behavior for the `L` docking gesture; `queue_and_other_non_dockable_identities_have_no_panel` covers representative non-dockables.
- **Help route loss.** Lossy identity projection is explicit and tested rather than silent; creating a box from a bare identity constructs Command.
- **Focus and close behavior.** Popping the focus stack restores the prior active identity; `Dialog::is_open` and `close_dialog` behavior were not changed.
- **Persistence, restart, contention, cancellation.** No persistence, concurrency, scheduler, cancellation, or restart path changed; M006 is a frontend-local table refactor. Existing close/dock stale-widget behavior is untouched.

## 7. Migration and compatibility review

No storage schema, storage layout version, protocol DTO, configuration key, CLI surface, command catalog, authorization descriptor, or wire payload changed. `Dialog` and `DialogType` remain public enums with the same variant names and payload shapes; both `From` trait implementations and `DialogType::dock_target` remain callable with the same signatures, now generated from the table. `App::dock_target` keeps its signature and delegates. No dialog, panel, or dockable identity was added or removed. Rollback is a source revert of `b5f42b060`; no data migration, compatibility shim, or ADR is required.

## 8. Security review

M006 is frontend-local layout metadata. It changes no authorization check, permission evaluation, ToolBroker boundary, command ownership, daemon transport, filesystem path, or credential handling, and adds no logging, toast, or user-visible failure message. The mapping is a pure function over internal enum variants; malformed or unknown external input cannot reach it because it is not a deserialized or wire-facing type. `check_tui_dependency_direction.py` and the command-argument-contract guard pass, and no Cargo dependency or feature changed.

## 9. Documentation and operations

- `architecture/tui.md` — the `DialogType` inventory lists all 59 variants in source order and states that the table in `crates/codegg-tui/src/dialog_map.rs` derives both conversions and the optional dock target, with the HelpRoute lossiness explained; the docking section now points the box→panel map at `crates/codegg-tui/src/dialog_map.rs`; a dated 2026-12-18 source-verification note names the exact symbols checked.
- `.opencode/skills/tui/SKILL.md` — the `L` docking bullet names `DialogType::dock_target`, `crates/codegg-tui/src/dialog_map.rs`, and `App::dock_target` delegation; the `## Source verification` line was updated to 2026-12-18 with the mapping symbols. The skill corpus was trimmed to stay under its banked ceiling.
- `architecture/overview.md` — *Test functions* row moved 19,651 → 19,658 (`tests/` 4,072 · `src/` 5,698 · `crates/` 9,888) with a dated 2026-12-18 M006 reconciliation note; the other verified counts were re-measured and matched.
- `docs/comment-budget.toml` and `docs/test-portfolio.toml` — banked with the sanctioned scripts.
- No operator command, diagnostics surface, or recovery procedure changed; no new static guard was added because compiler exhaustiveness plus the table round-trip covers the mapping and the existing `Dialog::is_open` guard still passes.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | `scripts/verify.sh scoped`, `scripts/verify.sh full`, hosted CI, and push were not run under workorder 3's local quick-iteration rule. | Wider workspace and full guard tier were not re-run against `b5f42b060`; the TUI crate, `tui_render` family, and quick guard tier were verified. | Run scoped/full verification in hosted CI before merge. |
| low | Three pre-existing TUI library tests fail on the baseline: `async_cmd_tests::attach_mode_with_a_remote_channel_still_uses_the_remote_input_path`, `async_cmd_tests::socket_daemon_mode_never_takes_the_remote_input_path`, and `command_route::command_route_tests::a_frontend_effect_is_dispatched_from_the_declared_action`. | The full TUI lib suite is not green independently of M006. | Address in a separate corrective plan; M006 did not touch these paths. |
| low | `Dialog::is_open` remains a separate explicit per-variant list in `app/types.rs` rather than being derived from `dialog_map!`. | Adding a variant requires editing both the table and `is_open`; the argument-contract guard fails if `is_open` omits a variant. | No action now; the guard enforces completeness. |
| low | The retired incomplete round-trip test named 54 of 59 variants; no earlier test caught the five missing cases because the map's exhaustive matches still required an arm per variant, but round-trip coverage was partial. | Closed by `ALL` and `every_dialog_identity_round_trips_through_its_default_box`; no remaining gap. | None. |

## 11. Roadmap disposition

M006 is closed. With M001–M005 already closed on 2026-12-18, all six milestones of the maintainability-quality-corrective roadmap are complete, so the roadmap's completion definition is met and its status moves to closed. There is no next dependency inside this roadmap. Workorder 3 Goal 6 is complete; Goal 7 (skill review) remains next.

## 12. Registry updates

- `plans/registry.md` — maintainability roadmap row updated to closed with M001–M006 closed 2026-12-18 (M006 implementation `b5f42b060`); M006 implementation row marked closed 2026-12-18 with closure link and implementation evidence; dated changelog entry appended under Source verification.
- `plans/subsystems/maintainability-quality-corrective-addendum.md` — roadmap `Status` moved to closed; milestone status row 6 marked closed 2026-12-18 with closure link, implementation commit, and evidence summary; dated source verification entry appended.
- `plans/implementation/maintainability-quality-corrective/006-dialog-type-single-source-map.md` — status updated to `closed 2026-12-18 — closure plans/closure/maintainability-quality-corrective/006-status.md` with dated source verification entry.
- `plans/closure/maintainability-quality-corrective/006-status.md` — this closure record.

## Source verification

2026-12-18 — verified at implementation commit `b5f42b060` against implementation baseline `4175d8fbe` and review baseline `b8cb8e4d6e1e054923e6cc5ea74107f5d6fde` by inspecting `crates/codegg-tui/src/dialog_map.rs` (`dialog_map!`, both `From` impls, `DialogType::dock_target`, `ALL`), `crates/codegg-tui/src/app/types.rs::Dialog::is_open`, `crates/codegg-tui/src/components/component.rs::DialogType`, `crates/codegg-tui/src/components/dialogs/help.rs::HelpRoute`, `crates/codegg-tui/src/components/dialogs/info.rs::InfoDialog::dialog_type_for_info_type`, `crates/codegg-tui/src/app/mod.rs::App::dock_target`, `crates/codegg-tui/src/commands/panels.rs`, `crates/codegg-tui/src/components/component/focus.rs`, `crates/codegg-tui/src/components/dialogs/queue.rs`, `architecture/tui.md`, `architecture/overview.md`, `.opencode/skills/tui/SKILL.md`, `docs/comment-budget.toml`, and `docs/test-portfolio.toml`, and by running `cargo check -p codegg-tui`, `cargo fmt --all -- --check`, the focused `dialog_map`, focus, panels, `tui_render`, and full TUI library tests, `scripts/verify.sh quick`, and the guards and budget writers recorded in `4.
