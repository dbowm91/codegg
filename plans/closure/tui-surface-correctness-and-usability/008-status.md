# TUI Surface Correctness and Usability M008 — Closure

Status: **conditionally closed — W1–W3 landed; the restart receipt remains outstanding (`receipts/integration-pass.md` §5)**
Date: 2026-12-03
Implementation plan: `plans/implementation/tui-surface-correctness-and-usability/008-persisted-and-projected-state-truthfulness.md`
Roadmap: `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` §7

## Result

The tab-summary refresh now writes only from a stream matching the requested tab and warns without overwriting the prior summary when none matches. Per-tab cursor metadata now uses the existing summary-map bound and eviction rule. The manifest now records the sidebar visibility the application actually has: `snapshot_from_tabs_with_sidebar` takes the observed value and both production save sites pass `App::ui_state.sidebar_visible`, while `snapshot_from_tabs` records `None` rather than inventing `true`. No manifest schema, loader, byte bound or migration changed.

## Requirement-to-evidence matrix (§13)

| Acceptance criterion | Evidence | Disposition |
|---|---|---|
| A manifest written with the sidebar hidden records and restores hidden state | `snapshot_from_tabs_with_sidebar` records the value it is given; `App::schedule_manifest_save` and `App::flush_manifest` pass `Some(self.ui_state.sidebar_visible)`; `snapshot_from_tabs` records `None`. `a_snapshot_records_the_sidebar_visibility_it_was_given` and `an_unknown_sidebar_preference_is_omitted_rather_than_invented` pass. The restart receipt is pending the integration pass. | **Pass (unit); restart receipt pending** |
| Per-tab cursor state stays within its bound during tab churn | `ProjectionClientState::set_cursor` uses `MAX_TAB_PROJECTION_SUMMARIES` and the summary map's active-tab-preserving eviction shape. `cursors_bounded_to_summary_max` failed before the change and passed after it. | **Pass** |
| A tab summary comes only from its matching stream; no match preserves the old summary and reports the mismatch | `summary_refresh_without_a_matching_stream_keeps_previous_value` failed against the baseline because the unrelated stream's `sess` snapshot replaced `previous-session`; it passed after `refresh_tab_summary_from_controller` became strict and warned on no match. | **Pass** |

## Fixes and symbols

- `ProjectionClientState::refresh_tab_summary_from_controller`: selects a matching stream only; on no match it emits a warning and leaves the existing summary intact.
- `ProjectionClientState::set_cursor`: caps the cursor map using `MAX_TAB_PROJECTION_SUMMARIES` and the same active-tab-preserving eviction rule as `upsert_tab_summary`.
- `app::state::snapshot::snapshot_from_tabs_with_sidebar`: the preference-aware builder; `snapshot_from_tabs` delegates with `None` so an unknown value is omitted, never invented.
- `App::schedule_manifest_save`, `App::flush_manifest`: both pass `Some(self.ui_state.sidebar_visible)`. This is the ownership widening the partial record asked for; `app/mod.rs` was free once M001 landed.

## Test-first evidence

- Summary refresh: `cargo test -p codegg-tui --lib summary_refresh_without_a_matching_stream_keeps_previous_value --locked` failed against the pre-fix code (exit 101): actual session `sess`, expected preserved `previous-session`. The same command passed after the fix (exit 0).
- Cursor bound: `cargo test -p codegg-tui --lib cursors_bounded_to_summary_max --locked` failed against the pre-fix code (exit 101) because the map exceeded the existing bound. The same command passed after the fix (exit 0).
- Snapshot preference: the two new tests are red against the baseline by construction — the baseline builder wrote `Some(true)` unconditionally, so both `Some(false)` and `None` assertions fail against it. That is reasoned from the baseline source, not re-run after the change; the tests pass on the fixed tree (`cargo test -p codegg-tui --lib app::state::snapshot`: 8 passed).

## Invariant review (§4)

- Manifest format, loader, byte bound, atomic write and restore behavior were not changed.
- Sidebar visibility remains a derived UI mirror; no behavior branches on it were changed.
- The cursor map is now bounded by the sibling map's existing bound and eviction rule; the summary map's existing bound is unchanged.
- No storage migration or protocol change was made.
- No Rust comments were added.

## Verification

| Command | Result |
|---|---|
| `rustfmt --edition 2021 --check crates/codegg-tui/src/app/state/projection_client.rs` (final run) | pass (exit 0); the first run found only a line-wrap, corrected before the final run |
| `cargo test -p codegg-tui --lib summary_refresh_without_a_matching_stream_keeps_previous_value --locked` (before / after) | expected failure (exit 101) / pass (exit 0) |
| `cargo test -p codegg-tui --lib cursors_bounded_to_summary_max --locked` (before / after) | expected failure (exit 101) / pass (exit 0) |
| `cargo test -p codegg-tui --lib --locked` | exit 101 at the time: 3,498 passed, 1 ignored, and `components::dialogs::tree::tests::flattening_preserves_depth_for_expanded_children` failing — M001's in-flight test-first state, not this milestone's. M001 landed green afterwards. |
| `cargo test -p codegg-tui --lib app::state::snapshot` (after W3) | pass (exit 0): 8 passed. |
| `rustfmt --edition 2021 --check crates/codegg-tui/src/app/state/snapshot.rs crates/codegg-tui/src/app/mod.rs` | pass (exit 0). |
| `cargo test -p codegg-tui --test tui_render --locked` | pass (exit 0): 1,257 passed |
| `cargo clippy -p codegg-tui --all-targets --locked -- -D warnings` | pass (exit 0) |
| `python3 scripts/audit_legibility.py --check` | pass (exit 0); no bank command was run |
| `scripts/verify.sh quick` | not run, as instructed |

## Live receipt — pending integration pass

Required restart receipt: hide the sidebar, restart the frontend, and confirm the preference survives, at 150x45. **Not captured**; the production preference wiring is blocked as above. The multi-tab summary defect has no live receipt in this environment; its evidence is the baseline-failing unit test and the passing post-fix test.

## Residual blockers and dispositions

- The production save call sites were authorized and updated after M001 released `app/mod.rs`. The only outstanding evidence item is the restart receipt, captured in the integration pass.
- The roadmap still marks M008 ready and the registry still lists the line as proposed / M008 ready; neither shared planning file was changed under this assignment.
- Shared documentation was not edited. The architecture/skill update should state that per-tab cursor state is bounded and tab summaries are refreshed only from matching streams; `docs/tui.md` currently has no sidebar-manifest claim, so no user-guide delta is indicated by inspection.

## Source verification

Verified 2026-12-03 against the M008 plan, the TUI state modules, the production manifest-save methods, the roadmap and registry, and the commands listed above. No live restart receipt was taken.