# Command Surface and Dialog Management M006 — the /themes box is a list

Status: closed (after M001 and M002)
Repository baseline: `0dd6274e0` (2026-12-01)

Source roadmap: `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` §7 M006

Long-term requirements:

- `plans/000-long-term-specification.md` §4.2 (Explicit ownership), §4.6
  (Progressive disclosure).
- `plans/001-terminology-and-domain-model.md` `### Command`.

Applicable ADRs: none. This milestone removes a rendering choice and adopts an
existing primitive; it introduces no boundary, no protocol and no storage.

Primary class: **polish**, with one invariant behind it (one list grammar).

## 1. Objective

The `/themes` box becomes a plain filterable list: one row per theme, no colour
code and no filled chips, wrap-around `j`/`k`, a bounded filter line shared with
the rest of the application, and its verbs on the frame's bottom edge. The
second, uncalled `Widget` render path is deleted rather than maintained.

## 2. Why this milestone is ready

- The owner has stated the target: remove the colour code and the coloured
  boxes, and make scrolling and filtering canonical with the rest of the app.
- The wrap policy already exists: `ScrollPolicy::Wrap` is implemented and
  unit-tested in `crates/codegg-tui/src/components/scroll.rs:99-100`, `:185-206`.
  The milestone gives it its first production caller.
- The filter grammar already exists, twice: `PanelListState`
  (`crates/codegg-tui/src/components/dialogs/panel_list.rs:32-318`) owns a
  bounded query, a `NOR`/`INS` badge, the shared key grammar and the filter row;
  `HelpDialog` (`crates/codegg-tui/src/components/dialogs/help.rs:80-260`) owns
  the same query grammar over rows. `panel_list.rs`'s own module docs make the
  rule explicit: the mechanics live in one place rather than in a third copy.
- The frame primitive exists: `Section::hint`
  (`crates/codegg-tui/src/components/section.rs:130-218`).
- Nothing in this milestone depends on an open decision. Roadmap D7 (the
  `/models` width) is a width question, and §5 puts width out of scope.

## 3. Current implementation evidence

- **Every theme costs two rows, and the second row is five coloured chips.**
  `push_theme_row` (`components/dialogs/theme.rs:370-397`) pushes the name row
  and then a row built from five `render_color_swatch` spans
  (`:353-368`); each span is `format!(" {} ", hex)` — eight columns of filled
  background per sample, roughly forty columns per theme — and the hex string is
  the colour code the owner named. `dialogs/theme.rs` is the one file
  `scripts/check_no_hardcoded_selection_colours.py:55-57` still exempts, for
  exactly the `Color::White => "ffffff"` mapping inside that swatch path.
- **The row budget is a hardcoded guess.** `count_visible_themes_in` (`:161-176`)
  budgets `2 + (selected ? 1 : 0)` lines per theme, and both render paths
  compute `max_lines = (area.height as usize).saturating_sub(6)` (`:256`,
  `:416`). At an inner height of 6 that yields zero visible themes: the box
  paints an empty body with no message.
- **The body wraps, so the painted window and the key clamp cannot agree.**
  Both paths render through `Paragraph::new(lines).wrap(Wrap { trim: true })`
  (`:284`, `:290`, `:440`). A row wider than the inner width becomes two visual
  rows that the line budget above did not count, so the number of themes the
  user sees is not the number `select_up`/`select_down` clamp against.
- **`visible_height` is sized by tests only.** The field defaults to 10
  (`:97`, `:122`) and `set_visible_height` (`:127-129`) has no production
  caller; its only callers are `crates/codegg-tui/tests/tui_render/tui.inc:2292-2555`.
- **There is no filter of any kind.** The file has no query field, no
  `InputMode`, no badge and no filter row; 50 bundled themes scroll past one
  keystroke at a time.
- **There are two render paths, and one of them is never called.**
  `render_body` (`:250-295`) is reached from `Component::render` (`:517-524`)
  and `render_in_panel` (`:514`); `impl Widget for &ThemePickerDialog`
  (`:399-448`) re-implements the same loop, adds a `" Select Theme "` body row
  that the real path does not paint, and then draws the same `Section`. No call
  site renders the picker as a `Widget`: every use goes through `Component`
  (`app/modal.rs:388-398`, `app/input.rs:444-481`, and the test fabrics in
  `tui_render/tui_theme_source_of_truth.inc:305`,
  `tui_render/invariants/fixtures.rs:134-137`,
  `tui_render/tui_panel_host_chrome.inc:563-589`).
- **Scrolling clamps at both ends.** `select_up` (`:178-190`) moves only when
  `selected > 0`; `select_down` (`:192-204`) moves only when
  `selected + 1 < len`. Roadmap closure `plans/closure/tui-modularity-and-render-invariants/009-status.md:442`
  records `ScrollPolicy::Wrap` as having no production caller.
- **The footer is a body line.** `theme_footer` (`:56-70`) is pushed as a
  `Line` after a blank spacer (`:266-274`, `:428-435`); no modal calls `.hint(`
  (M002 §3 measures the same thing tree-wide).

## 4. Invariants that must not regress

- **I1 one row per theme, and no colour of its own.** A row paints the theme's
  *name* in chrome colours; no row paints a candidate theme's own colours.
  The live preview is what shows a theme, not a swatch.
- **I2 the painted window and the cursor window are one number.** The count of
  rows painted is the count the cursor/clamp arithmetic uses, derived once from
  the inner height and the fixed chrome rows.
- **I3 no body wraps.** A list body must not use `Wrap`: a wrapped row is a
  visual row the budget cannot see.
- **I4 the behaviour already promised stays.** Live preview, `Enter` commit,
  `Esc` revert-then-close, and the two states' distinct hint wording
  (`hint_settled`/`hint_previewing`, `:36-54`) all survive.
- **I5 the docked column keeps working.** `SidePanelId::Themes`
  (`panels/mod.rs:506`, `:563`, `:602`, `:646`, `:695`, `:739`, `:852`) renders
  the same rows and cursor through `render_in_panel`, and the host's chrome is
  not painted twice (`tui_panel_host_chrome.inc:563-566`).
- **I6 a filter is a filter, not a second command.** Typing narrows rows; no
  new command, alias or catalog identity appears in this milestone.

## 5. Scope

**In:** `components/dialogs/theme.rs`; a new `components/list_filter.rs`;
`components/dialogs/panel_list.rs` re-expressed over it; `ListCursor::page` in
`components/scroll.rs`; the theme assertions in
`tests/tui_render/tui.inc`, `tui_panel_host_chrome.inc` and
`tui_theme_source_of_truth.inc`; the `theme.rs` entry in
`scripts/check_no_hardcoded_selection_colours.py`.

**Out:** the dialog's area — width stays the legacy 60% and height stays
`legacy_height` while D7 is open, so the sizing work belongs to M002 and not to
this milestone; adopting the filter in `ModelDialog` and `HelpDialog`; the
`/theme list|use|reload|diagnostics` argument forms
(`app/mod.rs:8050-8130`), which are untouched; any change to the theme
registry or to `Theme`.

## 6. Required production changes

**A shared list filter.** A new `components/list_filter.rs` owns
`ListFilter { query: String, mode: InputMode }` with `MAX_QUERY_LEN = 48`,
`filtering()`, `push`/`pop`/`clear`, `matches(terms: &[&str])`, the shared key
grammar (Esc ladder, arrows, `j`/`k` in Normal, `i`/`a`, bounded text in Insert),
and the two render helpers `filter_row(theme, subject)` and `mode_badge(theme)`.
Those are moved out of `panel_list.rs`, whose `PanelListState` keeps its registry
cursor, its `appears`/`effective_cursor`/`shown`/`scroll` logic and delegates the
rest. `panel_list.rs`'s behaviour must not change: its tests
(`panel_list.rs:320-384`) are the control case.

**Paging never wraps; stepping does.** `ListCursor::page`
(`components/scroll.rs:105-111`) currently loops `visible` times through
`step_index`, which under `ScrollPolicy::Wrap` wraps mid-page and can skip a
window. It becomes a clamped window step
(`index.saturating_add/sub(visible.max(1))`, clamped to `len - 1`). That is
byte-identical under `Clamp` — the existing page tests (`scroll.rs:308-327`) must pass
unchanged — and is the only behaviour `Wrap` gains.

**One row per theme.** `push_theme_row` becomes a single `Line`: the selection
marker, the display name, and nothing else. `render_color_swatch`,
`color_to_rgb`, `color_to_rgb_string`, `fill_of` and `UNMEASURABLE_FILL` are
deleted with it, because the swatch is their only caller (`:306-368`); the
`Rgb` and `derive_text_on` imports go with them (`derive_text_on` itself stays —
`crates/codegg-tui/src/theme.rs:97`, `:102` still use it).

**One body, one budget.** `render_body` keeps the row loop and computes the
visible count once from the inner height minus the chrome it will actually
paint (filter row, spacer, hint). `impl Widget for &ThemePickerDialog` is
deleted; nothing calls it, and its `" Select Theme "` body row is a second
header the real path never paints.

**The filter line.** Rows are matched against the display name and the id, so a
user who knows `cyber-red` can type it. The filter row reads `search <query>_`
while filtering, `i to filter themes` in Normal with an empty query, and
`type to filter themes…` in Insert; the `NOR`/`INS` badge rides the same row, and
the typed text is `theme.primary` (not `Span::raw`).

**The Esc ladder, in order.** Insert → Normal (query kept); Normal with a
non-empty query → clear it; Normal with an empty query → the existing
revert-then-close behaviour (`TuiMsg::ThemeRevert` when previewing, otherwise
`TuiMsg::CloseDialog`). The preview is never reverted by the first Esc, so a
user who typed a filter does not lose their position.

**The hint.** The footer moves to `Section::new("Themes", theme).focused(true)
.hint(&theme_footer(self))` on the owned path, and the footer `Line` plus its
blank spacer are deleted. The hosted path paints no hint: the host owns the
edge (`SectionFrame::Hosted`).

**The colour guard loses an exemption.** `scripts/check_no_hardcoded_selection_colours.py`
drops `theme.rs` from `ALLOWED_FILES` (`:55-57`) and the sentence that explains
it. The guard does **not** detect a stale entry — it simply `continue`s past the
file (`:120`) — so the entry must be removed deliberately and the guard re-run
to prove nothing else in the file needed it.

## 7. Ordered work packages

**WP1 — the filter and the cursor primitives.** Intent: the shared grammar
exists before a box adopts it. Acceptance: `ListFilter` unit tests cover the
bounded query, the Esc ladder and the AND-matching rule;
`ListCursor::page` clamps under `Wrap` and the existing page tests are
unchanged.

**WP2 — `PanelListState` over `ListFilter`.** Intent: prove the extraction is
behaviour-preserving on a box that already ships. Acceptance: every existing
`panel_list` test passes without an edit.

**WP3 — the picker's rows.** Intent: one row per theme, no colour. Acceptance:
a rendered buffer at 40×20 with five themes contains five name rows, no `#`
character anywhere in the body, and no cell whose background is a candidate
theme's colour.

**WP4 — the picker's cursor and filter.** Intent: wrap stepping, clamped paging,
and a filter that narrows rows. Acceptance: `j` on the last theme selects the
first and `k` on the first selects the last; `PageDown` on the last page does not
wrap; typing `red` narrows to the matching themes and `Esc` clears rather than
closing.

**WP5 — the frame and the dead path.** Intent: the verbs on the edge, one body.
Acceptance: the hint text is on the row inside the bottom edge and no body row
contains it; `theme_leaves_the_panel_chrome_alone` still passes; the `Widget`
impl is gone.

**WP6 — the guard and the tests.** Intent: the exemption does not outlive the
code it excused. Acceptance: `check_no_hardcoded_selection_colours.py` exits 0
with `theme.rs` removed from `ALLOWED_FILES`.

## 8. Failure, cancellation, restart, contention semantics

Presentation only. No durable state, no wire change, no concurrency. `Esc` while
previewing still reverts, and a dismissed dialog still reverts through the
generic close path (`app/mod.rs:7145-7158`), which is unchanged.

## 9. Compatibility and migration

None. No preference, catalog, wire or storage change. The one visible delta is
that the box lists one row per theme instead of two, which roughly doubles how
many themes fit before scrolling is needed — the point of the change.

## 10. Required tests

- `rows_are_one_line_and_carry_no_colour_code`: a rendered buffer contains the
  theme names and no `#`; the row below a name is the next name, not a chip row.
- `no_cell_paints_a_candidate_themes_colour`: with a light sample theme in the
  list and a dark chrome, no body cell's background equals the sample's
  `primary`.
- `wrap_moves_bottom_to_top_and_top_to_last`: `select_down` at the end selects
  index 0 and `select_up` at the start selects `len - 1`.
- `paging_does_not_wrap`: from the last page, `page_down` holds; from the first,
  `page_up` holds.
- `filter_narrows_rows_and_is_bounded`: `red` matches `Cyber Red`; 200 keystrokes
  stop at `MAX_QUERY_LEN`.
- `esc_ladder_clears_before_it_reverts`: Insert→Normal keeps the query; the next
  Esc clears it; only the third emits `ThemeRevert`/`CloseDialog`.
- `the_docked_column_paints_the_filter_row`: through `render_in_panel`, the
  filter row is present and the host's chrome is not overwritten.
- `hint_matches` in `tui_panel_host_chrome.inc:570-589` is extended with the
  filter verbs it now advertises; the two preview states remain distinguishable.
- **One test is deleted, deliberately.**
  `the_swatch_hex_reads_against_its_own_fill` (`dialogs/theme.rs:556-584`)
  asserts the contrast of a swatch's derived foreground against the swatch's own
  fill. With the swatch gone there is no pair to measure, and a test asserting
  the contrast of a span that is never painted would be a fiction. The deletion
  is recorded here and in the closure record; no other assertion is weakened.
- The `set_visible_height` calls in `tests/tui_render/tui.inc:2292-2555` go with
  the field, and their assertions are re-expressed against the row count the box
  now paints.

## 11. Required verification commands

```bash
python3 scripts/check_no_hardcoded_selection_colours.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
cargo test -p codegg-tui --lib -- components::dialogs::theme components::scroll
cargo test -p codegg-tui --test tui_render
cargo clippy -p codegg-tui --lib --tests -- -D warnings
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/tui.md`: the theme-picker section records one row per theme, the
  shared filter grammar, and that stepping wraps while paging clamps.
- `architecture/theme.md`: if it cites the swatch as the legibility argument for
  colour samples, the citation is removed with the code; the derived-token
  contract (`derive_text_on`) is unaffected.
- `docs/tui.md` Themes: the key list gains the filter keys.
- `docs/comment-budget.toml`: re-bank if the additions exceed a ceiling; never
  raise a ceiling silently.

## 13. Acceptance criteria (externally observable)

1. `/themes` lists one row per theme and prints no hex code.
2. No theme row paints a candidate theme's colour behind its text.
3. `k` on the first theme selects the last and `j` on the last selects the first.
4. `PageDown`/`PageUp` stop at the ends.
5. Typing narrows the list; `Esc` clears the filter before it reverts the
   preview.
6. The verbs are on the bottom edge, and the box no longer paints an empty body
   at a small height.
7. The docked Themes column shows the same rows and the same filter row.

## 14. Stop conditions

- If the filter cannot be handed to the docked column without the host also
  handling its keys, stop: a filter that only works in the modal would be a
  second grammar, which is the defect this milestone removes.
- If removing the swatch leaves `derive_text_on` unused anywhere, stop and
  report: it is a derived-token primitive other modules read
  (`crates/codegg-tui/src/theme.rs:97`, `:102`), so an unused claim would mean one
  of those reads moved, which is a different change.
- If `ListCursor::page`'s clamped form changes any existing page test outcome,
  stop: that would mean `Clamp` was not already clamped and the assumption
  behind the change is wrong.
- If `panel_list`'s tests need an edit to accommodate the extraction, stop: the
  extraction is not behaviour-preserving and the shape is wrong.

## 15. Closure evidence required

A 120×30 receipt of the modal and one of the docked column, each showing one row
per theme, the filter row and the hint on the bottom edge; the guard output
before and after the `ALLOWED_FILES` edit; the deleted test named with its
reason; `verify.sh quick` exit 0.

## 16. Handoff notes

- **The owner's two words are the whole specification for the row.** 'Remove the
  color code and colored boxes' means the hex string and the filled chip. It
  does not mean the selection highlight, which stays `theme.selection` with
  `theme.selection_text` — a selected row is a filled surface and keeps its
  derived foreground (`plans/adrs/ADR-0062-bundled-palette-contrast-authority.md`).
- **The id is still not printed.** The row is the display name, as today; `Enter`
  commits `theme.id` (`:490-496`), so the id is not needed on screen. A reader
  who needs the id has `/theme list`.
- **No new guard.** The properties here are per-surface and a source guard cannot
  see a painted window; the render assertions in §10 are the check, and M002
  does not cover this box's row budget.
- **D7 stays out of this milestone.** Width is unchanged; the box keeps
  `legacy_height` and the default 60% width.
- **The `Widget` impl is dead, not dormant.** Before deleting it, re-run
- `grep -rn 'render_widget(&picker\|render_widget(picker' crates/codegg-tui` and
  confirm it is still empty; if a caller appeared, delete the duplicate loop and
  keep one path rather than keeping both.