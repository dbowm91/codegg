# Maintainability and Quality Milestone 004 — Closure Status

Status: closed

Source implementation plan:

- `plans/implementation/maintainability-quality-corrective/004-tui-list-painter-and-facade-consolidation.md`

Source subsystem roadmap:

- `plans/subsystems/maintainability-quality-corrective-addendum.md#milestone-4--tui-list-painter-and-completion-facade`

Repository baseline reviewed: `b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde`
Implementation baseline: `85eca17acc549f0f2bef480ae1ad49d97a531f32`

Implementation commit:

- `28a0ec4b8` — refactor(tui): share list painter and type completion facades

## 1. Executive finding

M004 is closed. Four ListCursor dialog renderers — queue, research runs list, review file list, and security-review list — now paint their visible cursor window through the shared `paint_list_rows` painter with `row_budget`, `ListPaint`, and `RowStyles`, while preserving each dialog's offset, selected index, selected/plain styles, row budget, wrapping, empty state, and custom row content. `keybind.rs`, `tree.rs`, and `theme.rs` are retained on their custom row policies for concrete behavior reasons, and `components/dialogs/template.rs` remains the pre-existing adopter.

The primitive-heavy `App::apply_presence_snapshot` and `App::apply_observe_subscribed` pass-through wrappers now take frontend-local typed completion structs (`PresenceSnapshotCompletion` and `ObserveSubscribedCompletion`), and the dispatcher, command appliers, no-core paths, and all in-tree callers were migrated without changing `TuiCommand` variants, wire DTOs, request IDs, reconnect epochs, stale-result handling, or daemon authority.

Before/after styled-frame capture across all four dialogs at narrow and normal sizes is byte-identical. Focused painter, dialog, completion, stale-generation, and affected integration tests pass; the full TUI library sweep shows only the three pre-existing baseline failures (plus one ignored test), and the two pre-existing queue copy and observe-lifecycle integration failures were reproduced identically at the clean baseline. `scripts/verify.sh quick` and all formatting, planning, legibility, documentation, skill, comment-budget, and test-portfolio guards pass. Per workorder 3's local quick-iteration rules, `scripts/verify.sh scoped` (which widens to the whole workspace here), `scripts/verify.sh full`, hosted CI, and push were not run; verified scope is recorded in §4. No wire, storage, schema, configuration, or user-visible contract changed, and no ADR was required.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Eligible list dialogs share the painter | Queue, research RunsList, review FileList, and security-review `render_list` call `paint_list_rows`; `components::list_paint::tests::adopted_dialogs_paint_through_the_shared_painter` locks the adopter table including `template.rs` | pass | Each migrated renderer dropped its manual scroll/selection row loop and keeps custom per-row construction in the callback |
| Every excluded dialog has a concrete behavior reason | `retained_dialogs_keep_their_custom_row_policy`; §3 retain matrix | pass | `keybind` (third waiting style, no offset window, appended conflict/instruction rows), `tree` (four-way zebra/archived/current/selected row styles + visible-height budget), `theme` (explicit `ScrollPolicy::Wrap` exclusion + custom `push_theme_row`) |
| Row style, filtering, selection, scrolling, viewport bounds, wrapping, and chrome unchanged | Styled before/after frames in `/Users/davidbowman/projects/screenshots/workorder3/m004/` (8 snapshots, byte-identical); focused range/style/budget tests for all four dialogs; `tui_render` family 126/126 and chrome/theme members pass | pass | Queue keeps Paragraph wrapping; research/review/security keep no-wrap `List`; offsets and row budgets asserted at 40x8, 80x14, 30x5, and 60x10 |
| Selected apply_* wrappers use typed inputs without changing reducer/command ownership or stale guards | `PresenceSnapshotCompletion` and `ObserveSubscribedCompletion` re-exported from `app`; dispatcher constructs them; command appliers destructure them and keep all stale/epoch logic; two `too_many_arguments` allowances removed | pass | `TuiCommand` variants unchanged; typed structs are frontend-local and non-serialized |
| Same completion events reach same handlers in same order; request and reconnect identifiers preserved; stale completions ignored | `snapshot_completion_carries_request_id_and_epoch`, `typed_snapshot_completion_keeps_fences_and_drops_stale_answers`, `subscribed_completion_retains_fence_and_drops_stale_generations`; migrated integration callers | pass | Tests cover stale request id, current apply, unauthorized/denied outcome, and old reconnect epoch |
| No protocol, wire, serde, command catalog, or storage change | Diff touches only `codegg-tui` source/tests plus `architecture/overview.md` and banked budget manifests; `TuiCommand` unchanged; storage layout version measured 105; no migration/config/protocol file edited | pass | Completion structs are non-serialized frontend-local types; rollback is a source revert |
| Existing render, route, and scoped checks pass | TUI lib 3,937 passed / 3 pre-existing failed / 1 ignored; `tui_render` family 126 passed; targeted `tui_render` and `core_daemon` members; `scripts/verify.sh quick` passed; scoped widening recorded in §4 | pass within recorded scope | All failures are pre-existing baseline failures reproduced before M004; scoped/full/CI not run per local rule |

## 3. Production implementation evidence

### Dialog adopt/retain decisions

| Dialog / renderer | Decision | Preserved behavior | Evidence |
|---|---|---|---|
| `components/dialogs/template.rs` | existing adopter (unchanged) | Existing list rendering | `list_paint` adopter test table |
| `components/dialogs/queue.rs` QueueDialog | adopt `paint_list_rows` | Offset `self.cursor.offset()`, selected `self.selected_index()`, `row_budget(rows_area.height, 0)`, selected `fg background / bg primary / BOLD`, plain `fg foreground`, marker/ordinal/due/body/status content, `detail_style(is_selected)`, Paragraph wrapping, `visible_height`, `clamp_selection`, empty state | `user_prompt_queue_paints_the_cursor_window_within_the_row_budget`; frames at 40x8 (offset 6, rows 5) and 80x14 (offset 0, rows 11) |
| `components/dialogs/research.rs` RunsList | adopt `paint_list_rows` | Offset/selection and `row_budget(inner.height, 0)`, selected `fg primary / bg selection / BOLD`, status icon/short id/question content, no-wrap `List` via `Line` to `ListItem` conversion, cursor placement, RunDetail untouched | `runs_list_paints_the_cursor_window_within_the_row_budget`; frames at 40x8 (offset 3, rows 6) and 80x14 (offset 0, rows 12) |
| `components/dialogs/review.rs` FileList | adopt `paint_list_rows` | Offset/selection and `row_budget(inner.height, 0)`, selected `fg primary / bg selection / BOLD`, kind marker/path/stats content, no-wrap `List` via `Line` to `ListItem` conversion, DiffView untouched | `components::dialogs::review::dialog_frame::file_list_paints_the_cursor_window_within_the_row_budget`; frames at 40x8 (offset 3, rows 6) and 80x14 (offset 0, rows 12) |
| `components/dialogs/security_review.rs` `render_list` | adopt `paint_list_rows` | Offset/selection and `row_budget(inner.height, 0)`, selected `fg primary / bg selection / BOLD`, kind/severity marker and title style, no-wrap `List` conversion, empty state and detail untouched | `render_list_paints_the_cursor_window_within_the_row_budget`; direct `SectionFrame::Owned` render at 30x5 (rows 3, selected 1) and 60x10 (rows 8, selected 3) |
| `components/dialogs/keybind.rs` | retain custom painter | Waiting-key third visual style distinct from selected, no cursor offset window, appended conflict/instruction rows not present in the list model | `retained_dialogs_keep_their_custom_row_policy` |
| `components/dialogs/tree.rs` | retain custom painter | Four-way per-row styles (zebra, archived, current, selected) and visible-height budget that the two-style `RowStyles` / painter API cannot express without changing presentation | `retained_dialogs_keep_their_custom_row_policy` |
| `components/dialogs/theme.rs` | retain custom painter | Plan excludes it because it uses `ScrollPolicy::Wrap`; renders via custom `push_theme_row` | Plan §3/§5; retained-style test |

The migrated renderers preserve bounded work: the painter clamps the painted range to the supplied row budget and list length, and the focused tests fail if the window stops short of its budget, paints rows above the offset, or (security review) paints a row beyond the budget.

### Typed completion mapping

| Surface | Before | After | Preserved fence |
|---|---|---|---|
| Presence snapshot | `App::apply_presence_snapshot` forwarded `request_id, project_id, snapshot, error, unauthorized, unsupported, reconnect_epoch` | `App::apply_presence_snapshot(PresenceSnapshotCompletion)` forwards one struct to `commands::presence::apply_presence_snapshot_loaded` | `ObserverState::request_matches` and reconnect-epoch check retained; stale request and old epoch still dropped |
| Observe subscribed | `App::apply_observe_subscribed` forwarded `request_id, project_id, session_id, subscription_id, cursor, projection, error, unauthorized, unsupported, reconnect_epoch` | `App::apply_observe_subscribed(ObserveSubscribedCompletion)` forwards one struct to `commands::observe::apply_observe_subscribed` | `ObserverState::request_matches` and reconnect-epoch check retained; stale request and old epoch still dropped |
| Dispatch | `runtime/command_dispatch.rs` unpacked `TuiCommand` variants into primitives | Dispatcher constructs the corresponding typed completion struct | `TuiCommand::PresenceSnapshotLoaded` and `TuiCommand::ObserveSubscribed` variants and fields unchanged |
| No-core paths | Command modules passed positional primitives | `commands/presence.rs` and `commands/observe.rs` build the same typed structs | Unsupported/error degradation text and flags unchanged |
| In-tree callers | Integration tests and unit tests called positional wrappers | `tests/tui_render/presence_m002_collaborators.inc` (3 sites) and `tests/core_daemon/presence_m003_observation.inc` (1 site) migrated; unit tests updated/added | `app` re-exports the structs for tests; no external caller exists in-tree |

Both `apply_presence_snapshot` and `apply_observe_subscribed` no longer carry `#[allow(clippy::too_many_arguments)]`. The structs are `pub`, frontend-local, and non-serialized; no wire DTO was reused or changed.

### Before/after styled-frame evidence

Provenance files:

- `/Users/davidbowman/projects/screenshots/workorder3/m004/frames-before.txt`
- `/Users/davidbowman/projects/screenshots/workorder3/m004/frames-after.txt`
- `/Users/davidbowman/projects/screenshots/workorder3/m004/frames.diff`

A temporary integration probe rendered full styled frames (glyph rows plus foreground/background/modifier style runs) for queue, research, review, and security review at narrow 40x8 and normal 80x14 after a warm paint and key presses that moved selection to index 8 (queue/research/review) or 3 (security_review). `frames.diff` contains only the cargo build timing line (`1.47s` versus `14.81s`); all eight styled frame snapshots are byte-identical before and after migration. The temporary probe file was removed; permanent focused cell/style/budget tests remain in the dialog modules.

## 4. Verification executed

### Commands run

```bash
cargo check -q -p codegg-tui
cargo fmt --all -- --check
cargo test -q -p codegg-tui --lib components::list_paint::tests
cargo test -q -p codegg-tui --lib components::dialogs::
cargo test -q -p codegg-tui --lib components::dialogs::queue::tests::user_prompt_queue_paints_the_cursor_window_within_the_row_budget
cargo test -q -p codegg-tui --lib components::dialogs::research::tests::runs_list_paints_the_cursor_window_within_the_row_budget
cargo test -q -p codegg-tui --lib components::dialogs::review::dialog_frame::file_list_paints_the_cursor_window_within_the_row_budget
cargo test -q -p codegg-tui --lib components::dialogs::security_review::tests::render_list_paints_the_cursor_window_within_the_row_budget
cargo test -q -p codegg-tui --lib commands::presence::
cargo test -q -p codegg-tui --lib commands::observe::
cargo test -q -p codegg-tui --test tui_render -- tui_render
cargo test -q -p codegg-tui --test tui_render -- presence_m002_collaborators
cargo test -q -p codegg-tui --test tui_render -- user_prompt_queue_box
cargo test -q -p codegg-tui --test tui_render -- tui_panel_host_chrome
cargo test -q -p codegg-tui --test tui_render -- tui_theme_source_of_truth
cargo test -q -p codegg-tui --test tui_render -- tui_render::render_research_browser_dialog
cargo test -q -p codegg-tui --test tui_render -- tui_render::render_security_review_dialog
cargo test -q -p codegg-tui --test core_daemon -- presence_m003_observation::tui_collaborator_panel_links_to_observe_action
cargo test -q -p codegg-tui --test core_daemon -- presence_m003_observation::tui_observe_lifecycle_banner_policy_and_reconnect
cargo test -q -p codegg-tui --lib
scripts/verify.sh quick
python3 scripts/check_comment_budget.py --bank
python3 scripts/check_test_portfolio.py --bank --reason "..."
python3 scripts/check_comment_budget.py
python3 scripts/check_test_portfolio.py
python3 scripts/audit_legibility.py --check
python3 scripts/check_planning_corpus_authority.py
python3 scripts/check_doc_budget.py
python3 scripts/check_first_party_skills.py
python3 scripts/check-core-boundary.sh
python3 scripts/measure_overview_counts.py
python3 scripts/measure_test_portfolio.py
```

### Results

| Command | Result |
|---|---|
| `cargo check -q -p codegg-tui` | exit 0 (pre-existing workspace/package and deprecated `AsyncFd::new` warnings only; no errors) |
| `cargo fmt --all -- --check` | exit 0 |
| `cargo test -q -p codegg-tui --lib components::list_paint::tests` | 8 passed, 0 failed |
| `cargo test -q -p codegg-tui --lib components::dialogs::` | 571 passed, 0 failed, 1 ignored |
| Queue focused painter test | 1 passed, 0 failed |
| Research focused painter test | 1 passed, 0 failed |
| Review focused painter test | 1 passed, 0 failed |
| Security-review focused painter test | 1 passed, 0 failed |
| `cargo test -q -p codegg-tui --lib commands::presence::` | 2 passed, 0 failed |
| `cargo test -q -p codegg-tui --lib commands::observe::` | 10 passed, 0 failed |
| `cargo test -q -p codegg-tui --test tui_render -- tui_render` | 126 passed, 0 failed (1,175 filtered) |
| `presence_m002_collaborators` | 12 passed, 0 failed |
| `user_prompt_queue_box` | 68 passed, 2 failed, 0 failed new — same two copy/toast failures reproduced identically at clean baseline `85eca17ac` |
| `tui_panel_host_chrome` | 24 passed, 0 failed |
| `tui_theme_source_of_truth` | 9 passed, 0 failed |
| `tui_render::render_research_browser_dialog` | 1 passed, 0 failed |
| `tui_render::render_security_review_dialog` | 1 passed, 0 failed |
| `tui_collaborator_panel_links_to_observe_action` | 1 passed, 0 failed |
| `tui_observe_lifecycle_banner_policy_and_reconnect` | 1 failed at `app.is_observing()` — reproduced identically at clean baseline `85eca17ac` |
| `cargo test -q -p codegg-tui --lib` | 3,937 passed, 3 failed, 1 ignored; failures are `async_cmd_tests::attach_mode_with_a_remote_channel_still_uses_the_remote_input_path`, `async_cmd_tests::socket_daemon_mode_never_takes_the_remote_input_path`, and `command_route::command_route_tests::a_frontend_effect_is_dispatched_from_the_declared_action` — all among the pre-existing S008 WP-C baseline failures |
| `scripts/verify.sh quick` | passed (read-only guard tier, generated-asset checks, workspace type-check; exit 0) |
| `python3 scripts/check_comment_budget.py --bank` / guard | banked 1,643 files: 144,097 comment lines, 1,288,772 words, ratio 0.1244; guard passed |
| `python3 scripts/check_test_portfolio.py --bank --reason "M004 migrates four list dialogs to the shared painter and types presence/observe completions with focused regression tests"` | ceiling 19,634 → 19,643 (+9 tests); guard passed; measured tree 19,643 (tests 4,072 · src 5,698 · crates 9,873), 0 unattributed |
| `python3 scripts/audit_legibility.py --check` | OK; every gated metric at or under its recorded ceiling |
| `python3 scripts/check_planning_corpus_authority.py` | passed |
| `python3 scripts/check_doc_budget.py` | OK (AGENTS.md 25,186 / 32,768 bytes; 28/28 skills indexed) |
| `python3 scripts/check_first_party_skills.py` | passed |
| `scripts/check-core-boundary.sh` | passed |
| `python3 scripts/measure_overview_counts.py` | `codegg-core` modules 65; guard rows 141 / 121; storage layout version 105; integration test files 307 — all unchanged; only the test-function row moved |
| `python3 scripts/measure_test_portfolio.py` | total 19,643; tests 4,072 · src 5,698 · crates 9,873; baseline sha `85eca17acc549f0f2bef480ae1ad49d97a531f32` |

Skipped scope, recorded honestly: `scripts/verify.sh scoped` was not run because `scripts/scoped_selection.py --base 85eca17ac` widens the selection to the whole workspace (the edited `.inc` test files, `architecture/overview.md`, and budget manifests lie outside workspace-member ownership, so no test target can be ruled out); workorder 3 requires quick (<3 minute) local iteration and forbids `scripts/verify.sh full`. `scripts/verify.sh full`, hosted CI, push, and the broad workspace nextest sweep were therefore not run. The plan's required TUI checks were run with the exact family/member filters above; no full or scoped gate is claimed.

## 5. Invariant review

- **Rendering equivalence.** All eight styled frames (queue, research, review, security review at 40x8 and 80x14 with the stated selection index) are byte-identical; focused cell assertions pin selected and plain foreground/background/modifier styles at each tested width.
- **Offsets, budgets, and bounds.** Queue offset/visible height are 6/5 at 40x8 and 0/11 at 80x14; research and review are 3/6 and 0/12; security review paints 3 rows at 30x5 and 8 at 60x10 and rejects painting a row beyond the budget. The painter clamps to supplied budget and list length, so a list shrinking between cursor update and render cannot index out of range or paint past the viewport.
- **Wrapping and presentation.** Queue keeps `Paragraph` wrapping; research, review, and security review convert composed lines into no-wrap `List` items; empty states, `visible_height`, selection clamping, custom row decoration, and chrome remain unchanged. `theme.rs` wrap behavior and its recorded exception are untouched.
- **Completion ordering and stale guards.** Dispatcher arms still send the same variants with the same field values; appliers destructure the typed structs and retain `request_matches` checks for request id, project/session locator, and reconnect epoch. Stale request ids and pre-reconnect epochs are dropped; unauthorized completions still settle as denied.
- **Authority.** No new command catalog, wire variant, daemon request, or handler authority was added; completion structs carry only the fields that were previously forwarded positionally.
- **Pure painting.** `paint_list_rows` composes `Line` values and performs no I/O, allocation of shared state, or mutation; no new shared mutable state was introduced.

Stop conditions were checked: no wrapping, selection style, viewport, scroll policy, or custom row output changed; no completion type required a protocol change or crossed an authority boundary; no user-visible behavior difference appeared; and the TUI files were clean at the implementation baseline when edited.

## 6. Failure and recovery review

- **Stale completion after newer request.** `typed_snapshot_completion_keeps_fences_and_drops_stale_answers` issues two presence requests and proves the stale request id is dropped while the current one applies; `subscribed_completion_retains_fence_and_drops_stale_generations` proves the same for observe subscribe.
- **Reconnect epoch.** Both tests bump the reducer epoch and submit a completion carrying the old epoch; the target remains in its current state (`Loading`) rather than being settled by the late answer. Existing reconnect integration tests `presence_m002_collaborators::reconnect_flags_resync_and_drops_old_epoch`, `presence_m002_collaborators::stale_completion_is_dropped`, and `tui_collaborator_panel_links_to_observe_action` pass.
- **Unauthorized or unsupported outcomes.** The observe completion test applies a valid unauthorized completion and observes `ObserveStatus::Denied`; the no-core paths still set the existing unsupported/error flags and messages, and `presence_m002_collaborators::unauthorized_and_absent_render_identically` / `refresh_against_old_daemon_marks_unsupported` pass.
- **Malformed or shrinking lists.** The painter receives the current list length and a row budget derived from the area; it begins at the smaller of offset and list length and stops at the list end or budget. Painter unit tests cover the cursor row, offset clamping past the end, list shrink, and budget stops; the four focused dialog tests exercise 14-item lists with scrolled and zero-offset windows and the row-beyond-budget boundary (including a directly rendered 30x5 security-review box).
- **Cancellation.** No async or cancellation behavior changed: painting is synchronous, and the completion refactor preserves the existing spawn/task and dispatch paths. No new cancellation point was introduced.

## 7. Migration and compatibility review

No schema migration, table, column, storage layout version (measured 105, unchanged), protocol DTO, wire payload, configuration key, or command catalog changed. `TuiCommand::PresenceSnapshotLoaded` and `TuiCommand::ObserveSubscribed` keep their exact variant names and fields. `PresenceSnapshotCompletion` and `ObserveSubscribedCompletion` are additive frontend-local Rust types, non-serialized, and re-exported from `app` for test and caller migration; all in-tree callers were migrated in the same commit, so no compatibility shim was needed. Rollback is a source revert of implementation commit `28a0ec4b8` with no data migration; no legacy path was removed or altered.

## 8. Security review

No authorization or command authority changed. Presence and observe completions still pass through the existing command appliers and reducer guards; an unauthorized observe completion remains denied rather than treated as success, and observation still blocks prompt/permission/command input through the unchanged `ObserverState` policy. Completion structs contain the same snapshot/projection/error fields previously forwarded and add no secret or logging path. The painter is pure presentation code with no filesystem, network, or daemon access, so it cannot bypass authorization or expose additional data. `scripts/check-core-boundary.sh` passes and no crate dependency or manifest changed.

## 9. Documentation and operations

- Dialog rendering keeps existing module-level docs; the shared painter's contract and the retained custom policies are documented in code and tested by `components/list_paint.rs` tests.
- `PresenceSnapshotCompletion` and `ObserveSubscribedCompletion` carry field-level docs stating they are frontend-local and never serialized and that fences are retained by the applier.
- `architecture/overview.md`: re-measured with `python3 scripts/measure_overview_counts.py` and `python3 scripts/measure_test_portfolio.py`; *Test functions* moved 19,634 → **19,643** (`tests/` 4,072 · `src/` 5,698 · `crates/` 9,873); the Verified counts row was updated and a dated 2026-12-18 (maintainability M004) source verification entry appended; earlier entries were left unchanged.
- `docs/comment-budget.toml` was written only by `python3 scripts/check_comment_budget.py --bank`; `docs/test-portfolio.toml` was written only by `python3 scripts/check_test_portfolio.py --bank --reason ...`.
- No user-facing guide, architecture contract, ADR, or skill changed: rendering and command-boundary behavior are preserved, so plan §12's conditional contract update did not trigger.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | Pre-existing `user_prompt_queue_box` failures: `user_prompt_queue_an_unparseable_duration_sends_no_request_at_all` and `user_prompt_queue_an_unsettled_settlement_does_not_ask_the_user_to_resend` fail on toast-copy assertions. Both reproduced identically on clean baseline `85eca17ac` (68 passed / 2 failed). | Queue copy/toast behavior is already inconsistent before M004; rendering tests for the migrated dialog pass. | Track and fix separately in the owning queue copy work; not caused by M004. |
| low | Pre-existing `presence_m003_observation::tui_observe_lifecycle_banner_policy_and_reconnect` fails at `app.is_observing()` after `start_observe` without a daemon; reproduced identically on clean baseline `85eca17ac`. | The lifecycle banner test's expected degraded state differs from current observer behavior; the migrated collaborator-link test and all 10 observe command tests pass. | Owner review needed to decide whether the test expectation or no-core observer state should change; do not fold into M004. |
| low | Pre-existing full TUI library failures: current sweep records 3 failed among the 4 pre-existing S008 WP-C baseline failures (the fourth, `command_route::command_route_tests::the_models_fold_gives_each_form_its_own_kind`, passed in this run); none is touched by M004 files. | Residual cross-suite baseline risk is unchanged by this milestone. | Resolve in the owning corrective work when those baselines are addressed; M004 does not mask them. |
| low | `scripts/verify.sh scoped`, `scripts/verify.sh full`, hosted CI, push, and the broad workspace nextest sweep were not run in this local iteration (scoped widens to the whole workspace because edited `.inc` and doc paths are outside member ownership). | Residual cross-suite regression risk is bounded by the full TUI lib sweep, affected integration families, quick gate, and focused tests; no full-gate claim is made. | Run the pre-merge scoped/CI gate before merge; workorder 3 forbids local full and push. |

## 11. Roadmap disposition

M004 is closed. M001, M002, and M003 were already closed. M005 (CLI decomposition and TUI hygiene) and M006 (dialog type single-source map) remain ready for handoff; this closure creates no new hard dependency and unblocks none by itself. All six milestones must still be closed before the maintainability roadmap completion definition is met.

## 12. Registry updates

- `plans/registry.md` — maintainability roadmap row updated to show M001, M002, M003, and M004 closed 2026-12-18 (M004 implementation `28a0ec4b8`) and M005–M006 ready for handoff; M004 implementation row marked closed 2026-12-18 with closure link; dated changelog entry appended under Source verification.
- `plans/subsystems/maintainability-quality-corrective-addendum.md` — milestone status table row 4 changed to closed 2026-12-18 with closure record link and implementation commit; dated source verification entry appended; M005–M006 remain ready for handoff.
- `plans/implementation/maintainability-quality-corrective/004-tui-list-painter-and-facade-consolidation.md` — status updated to `implemented 2026-12-18 — closure plans/closure/maintainability-quality-corrective/004-status.md`.

## Source verification

2026-12-18 — verified at implementation commit `28a0ec4b8` against implementation baseline `85eca17ac` and review baseline `b8cb8e4d6` by inspecting `crates/codegg-tui/src/components/list_paint.rs`, `components/dialogs/{template,queue,research,review,security_review,keybind,tree,theme}.rs`, `commands/presence.rs`, `commands/observe.rs`, `app/mod.rs`, `runtime/command_dispatch.rs`, the two migrated integration modules, `architecture/overview.md`, `docs/comment-budget.toml`, and `docs/test-portfolio.toml`, and by running the focused unit/integration commands, styled-frame before/after capture, full TUI lib sweep, `scripts/verify.sh quick`, `scripts/check-core-boundary.sh`, `cargo fmt --all -- --check`, and the planning/legibility/document/skill/comment/test-portfolio guards listed in §4. Pre-existing baseline failures were reproduced at clean baseline `85eca17ac` and are recorded in §10.
