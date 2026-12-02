# Command Surface and Dialog Management M007 — Closure Status

Status: closed

Source implementation plan: `plans/implementation/command-surface-and-dialog-management-corrective/007-statusline-command.md`
Source subsystem roadmap: `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` §7 M007
Repository baseline reviewed: `0dd6274e0` (2026-12-01)

## 1. Executive finding

The footer is a set of **segments**, and `/statusline` is the box that edits them.
Eighteen ids in three slots, two of them pinned, every label compact, the whole
thing one row.

The footer used to be a bag of chips: `agent:build`, `reasoning:minimal`, `tasks:3`,
`shell:2`, `security` — each a tag and a value glued together with a colon. A chip
is a poor unit for a status line, because the tag says what the value means and
the value is the only part that changes. Every chip therefore spent its first
half repeating what the reader could already infer from the chip position. The
segment model splits the two: the **id** is what the table owns (`SPECS`), the
**label** is what the row paints, and a segment is omitted entirely when its
fact is absent.

**The duplication was found by a live run, not by a test.** The row read `build`
(the agent segment) *and* `agent build` (the raw `agent:build` chip leaking
through the activity segment). The cause was a hand-kept list of the tags the
activity segment must not render, and that list did not contain `agent`. The unit
fixture carried no `agent:` chip, so no test could see it. Ownership is now
**derived**: a chip belongs to the activity segment only when no segment of the row
already speaks that word — the `SPECS` table owns its ids, and the status owns the
word it is currently speaking. That rule also removed a pre-existing `security`
duplication.

**The count belongs to the segment that holds it.** `StatusKind::ShellRunning`
now carries the number of running shells and the row reads `shell 2`, the shape
`bg 3` already had. Before M007 the bar rendered the chip `shell:2` verbatim, so
the count was visible and a plain `shell` would have silently lost it. This is a
**plan deviation**, recorded in the plan at §17.1.

**The selection is persisted globally, and in socket mode through the config
file.** The live receipt found that a committed selection was **lost**: socket
mode has no preference store (`user_prefs = None`), so the commit wrote nothing.
The fix follows the theme: the selection is mirrored into the global config
(`statusline.segments`), the config seeds the selection at startup, and the
SQLite row wins when it is present. There is still **no daemon request, no
protocol change and no authorization surface**. See the plan at §17.3.

**Not claimed.** The catalog version landed at **20**, not 19: M003 and M007
composed, and the two bumps landed together. No dialog width moved; D7 is still
open.

## 2. Requirement-to-evidence matrix

| Criterion | Evidence | Result |
|---|---|---|
| The box lists every element, with the current ones ticked and a live preview | `the_painted_box_lists_the_sections_the_values_and_the_preview`, `the_preview_updates_on_every_toggle` (`crates/codegg-tui/src/components/dialogs/status_line.rs`); receipt `receipts/m007-statusline-box.svg` | met |
| Unticking removes an element from the footer on save; ticking adds it | `space_toggles_the_highlighted_row` (same file); receipts `m007-statusline-toggle.svg`, `m007-persist-toggle.svg` | met |
| `J`/`K` reorder within a slot and the footer follows the order | `the_reorder_pair_moves_the_row_inside_its_slot` (`status_line.rs`), `reordering_moves_an_element_only_within_its_own_slot` (`crates/codegg-tui/src/components/status_segments.rs`); receipt `m007-statusline-reorder.svg` | met |
| The compact labels are `build`, `minimal`, `tasks 3` | `the_compact_labels_drop_the_verbose_prefixes` (`status_segments.rs`) | met |
| The selection survives a restart | **live restart receipt**: `receipts/m007-persist-restart.svg`. Before the commit the footer read `idle   repo  build  default`; after the binary was closed and started again it read `repo   idle  /private/tmp/codegg-receipt-persist/repo  build  default` | met |
| A narrow terminal drops the middle before the right, and the footer stays one row | `overflow_drops_the_middle_before_the_right`, `one_row_footer_renders_status_and_tokens` (`crates/codegg-tui/src/components/status_bar.rs`) | met |
| `status` and the undo notice cannot be removed | `a_pinned_segment_cannot_be_toggled` (`status_segments.rs`), `a_pinned_row_refuses_the_toggle_key` (`status_line.rs`) | met |
| The reasoning level can be removed, and is shown on first launch | `every_reasoning_mode_yields_a_segment_when_it_is_selected`, `a_hidden_reasoning_segment_leaves_the_fact_available` (`status_segments.rs`), `the_default_selection_is_what_the_box_opens_with` (`status_line.rs`) | met |
| The byte-identical footer survives the refactor | `the_footer_is_byte_identical_after_the_refactor` (`status_bar.rs`) | met |
| No segment says the same fact twice | `a_chip_that_names_a_segment_is_never_rendered_by_the_activity_segment`, `the_agent_chip_does_not_repeat_the_agent_segment`, `the_security_chip_is_not_spoken_twice` (`status_segments.rs`) | met |
| The shell count is spoken once | `the_shell_count_is_spoken_by_the_segment_that_holds_it` (`status_segments.rs`) | met |
| The reasoning-surface guard still fails on a state-conditioned omission | `python3 scripts/check_tui_reasoning_surface.py` — exit 0, 5/5; `--self-test` — exit 0 | met |
| The selection is persisted in socket mode | `statusline_restore_prefers_db_and_preserves_config_on_missing_or_error` (`crates/codegg-tui/src/commands/appearance.rs`); the live restart receipt above; the global config file carries `statusline.segments` | met |
| The config mirror is a whole-value merge with a recorded provenance rule | `test_merge_configs_replaces_statusline_whole` (`crates/codegg-config/src/paths.rs`); `architecture/config-catalog.md` row `statusline` = whole-value / last-containing / 0 | met |

## 3. Production implementation evidence

- **`SPECS` is the single table.** Eighteen `SegmentSpec` entries, each with an id,
  a label, a slot, a default-on flag and a pinned flag. The box, the footer and
  the chip-ownership rule all read it; none of them keeps a second list.
- **The persisted form is one bounded line.** The selection is stored as the
  ordered ids joined into one comma-separated value, capped at 32 ids
  (`KEY_STATUSLINE_SEGMENTS`, `MAX_STATUSLINE_SEGMENTS`). An unknown id, a
  duplicate and an over-long value all resolve to a known selection rather
  than to a refusal.
- **Chip ownership is derived, never listed.** `chip_is_owned(tag, facts)` asks
  the table and the current status word, so a new segment cannot leak a chip.
- **The startup read has three outcomes.** A present SQLite row wins; an absent
  row keeps the config seed; a read error keeps the config seed. A display
  preference never makes a launch fail.
- **The commit writes both places.** SQLite when a store exists, and the global
  config always — the same two-step the theme uses. A failed config write toasts
  and leaves the live display changed, because a rollback would contradict the
  preview the user just approved.

## 4. Verification run

- `cargo test -q -p codegg-tui --lib` — 3473 passed, 0 failed, 1 ignored.
- `cargo test -q -p codegg-tui --test tui_render` — 1256 passed, 1 failed. The
  failure is `nested_runtime_command_dispatch::worktree_command_routes_without_waiting_on_a_runtime_handle`,
  which was re-verified as **pre-existing** at the stashed baseline.
- `cargo test -q -p codegg-config` — 146 passed, 0 failed.
- `python3 scripts/check_tui_reasoning_surface.py` — exit 0, 5/5; `--self-test` — exit 0.
- `python3 scripts/check_dialog_frame_conformance.py` — exit 0, 45 modules, 1 recorded exception.
- `python3 scripts/check_config_merge_coverage.py` — exit 0, 4/4.
- `python3 scripts/check_config_provenance.py` — exit 0, 7/7.
- `cargo build -p codegg-cli --bin codegg` — exit 0.
- `scripts/verify.sh full` — exit 100. The guard phase, the clippy gate and the
  trusted sandbox-helper build passed. The whole-workspace nextest sweep under the
  `ci` profile ran `18294 tests: 18294 passed, 0 failed, 12 skipped`. The bounded feature pass ran `5503 tests: 5497 passed, 6 failed, 5 skipped` when it was
  re-run to completion, and every one of its `6` failures is the pre-existing
  `lsp_completion_trajectory` red that the baseline `0dd6274e0` reproduces exactly
  (the findings below carry the evidence). The exit code is stated as it is rather than
  rounded to a claim this line did not earn.
- `scripts/verify.sh quick` — exit 0.
- Live receipt: `receipts/m007-persist-restart.svg` and `receipts/m007-persist-toggle.svg`.

## 5. Residuals

- **The catalog version is 20, not 19.** M003 and M007 composed; the two bumps
  landed in one tree. The closure note on the registry row records this.
- **The config file is a mirror, not the source of truth.** In socket mode there
  is no preference store, so the config file is the only place the selection can
  live; in the non-socket mode the SQLite row wins. A stale config file therefore
  does not override a newer database row, but a config-only edit does override
  the defaults.
- **The global config file carries the whole merged config.** That is the
  existing theme behaviour, inherited rather than introduced here: the file is
  rewritten with the merged values and every other section present as `null`.
  The statusline section is the only new content in it.
- **No Windows or Linux receipt.** Every receipt is macOS.

### Findings the line's sweep named

The whole-workspace sweep reaches past this milestone's own surface, so it
names four findings that are not this line's to fix. They are classified
here rather than folded in; the measured counts and the raw logs are in
[`receipts/verification-evidence.md`](receipts/verification-evidence.md).

- **`codegg-client::gui_client child_exit_before_readiness_returns_a_typed_startup_error`
  — pre-existing and flaky.** It fails identically at the baseline `0dd6274e0`
  in a detached worktree with its own target directory — 9 tests run, 8
  passed, 1 failed, and the one is this test — and `crates/codegg-client`
  carries no diff in this line. It then passed **12 of 12** repeat runs with
  the variant the fixture wants (`ChildExited("exit status exit status: 17")`),
  and it passed in the final whole-workspace sweep, so the red is a
  load-sensitive race in that fixture rather than a change here. It belongs to
  the `codegg-client` line and is **not** folded in.
- **`codegg::lsp_test_support lsp_completion_trajectory` — six tests, pre-existing
  and local-only.** They fail in the bounded feature pass and nowhere else:
  the whole-workspace sweep under the `ci` profile is clean, because that
  target is `required-features = ["lsp-test-support"]` (`Cargo.toml:408`) and
  CI never builds it. The baseline `0dd6274e0`, run in a detached worktree
  with its own target directory, reproduces the **identical six** — 12 tests
  run, 6 passed, 6 failed — against this tree's feature pass re-run to
  completion: 5503 tests run, 5497 passed, 6 failed, 5 skipped. No file in the
  LSP path carries a diff in this line: `git diff 0dd6274e0 -- crates/egglsp/
  crates/egglsp-test-server/ src/core/daemon_lsp.rs src/core/daemon_lsp_completion.rs
  tests/lsp_test_support/` is empty. **Not** folded in.
- **`tui_render::nested_runtime_command_dispatch::worktree_command_routes_without_waiting_on_a_runtime_handle`
  — a stale assertion, repaired out of scope.** It asserted the retired
  `/worktree` deep link, which `0c247005d` removed under an owner decision on
  the worktree-picker line; the fixture was never updated and fails identically
  at the baseline — `test result: FAILED. 0 passed; 1 failed`, panicking at
  `nested_runtime_command_dispatch.inc:156` with "/worktree must open the
  Workspace dashboard". The fixture now asserts the **current** contract — bare
  `/worktree` opens its own picker, the Workspace dashboard is absent, the
  route is not `Route::Workspace`, the list read is issued as a task, no toast,
  command mode exited — which is six assertions against the two it had.
- **`/worktree <name>` typed at the prompt never reaches the switch path** —
  pre-existing and out of scope. `App::slash_candidate_nodes` keeps "the last
  valid menu visible" when the filter matches no child, so Enter completes the
  highlighted `new` child and rewrites the typed line to `/worktree new`; the
  typed name never reaches `commands::worktree_picker::dispatch`. Observed
  directly: the prompt reads `/worktree no-such-worktree` before Enter, and
  after Enter the prompt is cleared, `command_mode` is false, `dialog` is
  `None`, no toast is raised and `pending_selector` is `None`. The completion
  path carries no diff in this line and the argument-source contract belongs to
  the worktree-picker line and ADR-0077. This line neither fixes it nor
  enshrines it: the repaired fixture drives **bare** `/worktree`.
