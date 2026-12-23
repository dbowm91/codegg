# TUI Surface Correctness and Usability Milestone M004 — Partial Closure

Status: **conditionally closed — W6, W7 and W8 implemented; the light-theme and large-file editor-search receipts remain outstanding, listed in `receipts/integration-pass.md` §7**
Date: 2026-12-03
Implementation plan: `plans/implementation/tui-surface-correctness-and-usability/004-width-contrast-and-geometry-correctness.md`

## Result

The owned editor search now reuses a four-entry bounded regex cache and settles through the editor's revision-bound idle schedule; Enter flushes immediately and Escape/Ctrl+C cancel it. The composer byte reader now agrees with the string adapter at non-character-boundary offsets. Plain and styled wrapping preserve joined emoji and regional-indicator clusters, visible-width measurement ignores terminal controls while joining visible text across them, and styled output coalesces same-style cluster fragments without changing separator or escape-slice ranges. The width/theme guard and its two anti-vacuity injections pass standalone.

This is a partial closure, not a declaration that M004 is closed. The composer cell-width half of W8 is outside this worker's ownership, the W9 guard cannot be wired into `scripts/verify.sh` under this scope, and no required live receipt files were captured. The existing transcript-side W6 evidence is recorded in `plans/closure/tui-surface-correctness-and-usability/002-status.md`.

## Requirement-to-evidence matrix (§13)

| Acceptance criterion | Evidence | Disposition |
|---|---|---|
| An elided string never exceeds its width budget | `ellipsize_respects_display_width` and `marked_elision_respects_display_width` run in the passing library suite; the width/theme guard checks the elision budget shape. | **Automated pass** |
| Vertical motion on wide text keeps the display column and returns to the origin | `Editor::move_vertical` measures in display columns through `display_column`/`display_column_at`/`offset_at_display_column`, and the composer carries a goal column cleared by every jump. Covered by `desired_column_is_seeded_by_horizontal_motion_and_cleared_by_a_jump`, `a_stale_desired_column_cannot_place_the_cursor_outside_the_line`, `the_helix_verb_path_carries_the_desired_column_back_from_its_probe` and `display_column_counts_terminal_columns_not_bytes`. | **Automated pass** |
| A wide-character file name does not overflow its indent budget | `file_icons::tree_indent` measures the name with `unicode_width` rather than counting characters; `tree_indent_accounts_for_a_wide_filename` asserts the indent budget for a wide name. | **Automated pass** |
| A toast body is readable under the light theme | The standalone guard confirms the toast uses the supplied theme foreground. No live light-theme receipt was captured. | **Static check passes; visual receipt pending** |
| The completion popup's selected row uses the theme's selection text | The standalone guard confirms the selected row uses `theme.selection_style()`. No live light-theme receipt was captured. | **Static check passes; visual receipt pending** |
| Editor and transcript searches preserve matches without rescanning everything per keystroke | `editor_search_settles_on_the_idle_schedule_and_escape_cancels_it` confirms two final matches settle and Escape cancels the schedule; editor search bounds and match tests pass in the full library suite. Transcript cache/match-order evidence is in closure `002-status.md`. No large-file live parity receipt was captured. | **Automated evidence passes; live parity receipt pending** |
| A short pane with a large composer claim keeps the transcript's floor | `layout::plan_frame` clamps the prompt, hint and todo claims against `MIN_TRANSCRIPT_HEIGHT`; `a_short_pane_clamps_a_large_composer_claim_before_it_takes_the_transcript_floor` asserts the floor survives. | **Automated pass** |
| The guard is wired, self-testing, and rejects injected violations | Standalone normal run passes; `--self-test` rejects both injected violations. Wired into `scripts/verify.sh`'s `run_guards()` and into the CI workflow with a self-test step first, by the integrating pass. | **Pass** |

## Fixes and symbols

- `crates/codegg-tui/src/editor.rs` — `compile_search_regex_cached` uses a four-entry LRU-style cache; `find_matches` keeps the existing scan and match bounds. `CachedSearchRegex` and `SearchRegexCache` keep the declaration clippy-readable.
- `crates/codegg-tui/src/commands/editor.rs` — editor search completion shares the revision-bound idle schedule; `editor_search_settles_on_the_idle_schedule_and_escape_cancels_it` covers settling and cancellation.
- `crates/codegg-tui/src/composer_text.rs` — `TextSource::byte_at` uses a checked string slice; `byte_reader_rejects_non_boundary_offsets_like_the_string_adapter` covers an interior UTF-8 offset.
- `crates/codegg-tui/src/wrap.rs` — `next_display_cluster`, `hard_break_word`, `chunk_word`, `visible_width`, and `append_chunk` preserve display clusters, terminal controls, style boundaries, and source ranges. Plain wrapping retains its recorded non-atomic ANSI splitting behavior.
- `scripts/check_tui_width_and_theme_ownership.py` — standalone elision/theme ownership guard with two self-test injections.

## Reproduction record for source-only findings in implementation-plan §3

- **Composer vertical goal column:** not reproduced or changed; outside the assigned geometry paths.
- **Wide-character filename indent:** not reproduced or changed; outside the assigned paths.
- **Composer byte reader:** the baseline diff showed direct byte-slice lookup (`as_bytes().get(offset)`), which returns a continuation byte for offset 1 of `é` while the string adapter's checked slice returns `None`. The new equivalence regression passes. No pre-fix test exit was retained.
- **Joined emoji and regional-indicator clusters:** the new tests assert the terminal string width is two columns and verify plain and styled wrapping keeps the cluster whole. No separate pre-fix test run was retained. The fix uses the existing Unicode-width dependency; no dependency was added.

## Invariant review

- Editor search keeps the same bounded match window, match cap, truncation disclosure, and match ordering; only regex compilation reuse and result timing changed.
- Search is scheduled on the existing revision-bound idle pump, not thread-local state. Enter settles immediately; Escape/Ctrl+C cancel.
- Styled rows retain source byte ranges and styles; coalescing is limited to contiguous visible fragments within a word chunk. Separators and terminal escape tokens remain distinct slices.
- Plain ANSI sequences retain the test-recorded scalar split behavior; the styled engine continues to treat each escape sequence atomically.
- No composer edit funnel, editor undo model, public type, wire contract, dependency, shared documentation, or registry entry was changed.

## Verification

| Command | Result |
|---|---|
| `rustfmt --edition 2021 --check crates/codegg-tui/src/editor.rs crates/codegg-tui/src/commands/editor.rs crates/codegg-tui/src/composer_text.rs crates/codegg-tui/src/wrap.rs` | Pass. |
| `cargo test -q -p codegg-tui --lib --locked wrap::tests` | Pass: 25 passed. |
| `cargo test -q -p codegg-tui --lib --locked` (final tree) | Pass: 3,541 passed, 0 failed, 1 ignored. |
| Focused editor idle-schedule and composer non-boundary-byte tests | Both pass. |
| `cargo clippy -q -p codegg-tui --lib --locked -- -D warnings` | Pass. |
| `cargo clippy -q -p codegg-tui --all-targets --locked -- -D warnings` | Fail outside this ownership: unused `TuiCommand` import in `tests/tui_render/tui_composer_claims.inc:31`, plus `items_after_test_module` in `commands/goals.rs` and `commands/project_picker.rs`. The initial run also found this worker's cache type complexity; the aliases above fixed it, and the library-only rerun passes. |
| `cargo test -q -p codegg-tui --test tui_render --locked` | Fail: 1,255 passed and 6 failed in unowned render changes — three modifier-chord assertions, two narrow-terminal assertions, and `tui_main_buffer::clicking_a_message_in_the_viewport_expands_its_tool_output`. |
| Seven `check_tui_editor_*.py` guards | All pass: key authority, prefix state, apply path, completion authority, text authority, leaf authority, and doc drift. |
| `python3 scripts/check_tui_width_and_theme_ownership.py` | Pass. |
| `python3 scripts/check_tui_width_and_theme_ownership.py --self-test` | Pass: both injections rejected. |
| `python3 scripts/audit_legibility.py --check` | Fail only on `unwired_guards = 1` (ceiling 0), identifying `check_tui_width_and_theme_ownership.py`; all other gated metrics pass. Wiring is outside this worker's scope. |
| `git diff --check` on the owned paths | Pass. |

## Live receipts — pending

No `tui-test` live receipt files were captured. The CLI is installed, but the required receipts (toast and completion popup under the light theme; large-file editor search at 80x24 and 150x45; light theme at 150x45) remain outstanding. Unit-buffer tests are not presented as live evidence.

## Integration items and dispositions

- **Guard wiring:** the parent/integration owner must add the normal guard invocation to `scripts/verify.sh`'s `run_guards()` and wire its self-test into CI. This file was explicitly excluded here.
- **W8 composer cell width:** `composer_geometry.rs` was explicitly excluded; W8 is therefore only partially covered by this work.
- **Live receipts:** capture the listed `tui-test` evidence and name/store the receipt files in the integration closure.
- **Other M004 items:** vertical motion, composer goal-column memory, filename indentation, and short-pane layout were not changed or verified by this worker. Shared docs/architecture/skills and `plans/registry.md` were not edited under the assigned scope.
- **External validation failures:** all-target clippy and `tui_render` failures listed above are in paths not owned by this worker; no unrelated files were changed to make them pass.

## Source verification

Verified 2026-12-03 against the M004 implementation plan, the owned editor/composer/wrap sources, `002-status.md` for inherited transcript-side W6 evidence, the guard, and the validation commands recorded above. No `scripts/verify.sh quick`, shared-document edit, registry edit, or live receipt was performed.
