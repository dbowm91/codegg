# Command Surface and Dialog Management M001 — the `/models` dialog tells the truth

Status: closed
Repository baseline: `0dd6274e0` (2026-12-01)

Source roadmap: `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` §7 M001

Long-term requirements:

- `plans/000-long-term-specification.md` §4.6 (Progressive disclosure).
- `plans/001-terminology-and-domain-model.md` §10 (Provider terms).

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (accepted;
  `/models` stays a frontend-effect surface).
- ADR-0049, ADR-0050 (accepted) — a reasoning selection is an ordinary selection.

Primary class: **capability**.

## 1. Objective

Every model row in `/models` states the reasoning levels that model offers, marks
a fallback when the model publishes none, and lets the user choose one from the
row with `h`/`l` or the arrow keys; the filter line's `NOR`/`INS` badge holds one
column while text is typed, and the typed text uses the theme's foreground.

## 2. Why this milestone is ready

- The key path already exists: `h`/`l` and Left/Right call `cycle_level`
  (`crates/codegg-tui/src/components/dialogs/model.rs:1249-1263`), `Enter` returns
  `TuiMsg::SelectModel { model, reasoning }` (`:1321-1327`), and the commit already
  carries the level into the durable request (`crates/codegg-tui/src/app/input.rs:88-117`).
- The derivation already exists: `reasoning_options` is the single rule for which
  options a capability admits, including the no-payload fallback
  (`crates/codegg-protocol/src/provider.rs:386`).
- The transport already exists: `SelectedModelDto::reasoning_capability` and the
  recorder `App::record_reasoning_capability` (`crates/codegg-tui/src/app/mod.rs:2764`).

No ADR is needed: the rule the box must obey is already decided in
`reasoning_options`, and this milestone stops disobeying it.

## 3. Current implementation evidence

- **The ladder is empty whenever the capability map is.** `ModelDialog::ladder`
  returns `Vec::new()` for a missing entry
  (`components/dialogs/model.rs:175-183`), so `ladder_spans` paints a muted
  em-dash (`:248-256`). `reasoning_options(None)` is documented as *not
  established, never nothing* and returns the known-label ladder plus an off
  option (`crates/codegg-protocol/src/provider.rs:386` onward). Two layers
  disagree, and the dialog is the one that is wrong.
- **The map is filled only by a session-selection response.**
  `TuiCommand::SessionSelectionLoaded` records each model's capability
  (`crates/codegg-tui/src/runtime/command_dispatch.rs:1475-1495`). `/models`
  itself never asks for that data; it is handed `Vec<String>` by
  `set_models` (`components/dialogs/model.rs:133`), which has already dropped the
  DTO. A box opened in a session that has not loaded a selection therefore has an
  empty map and paints every row with an em-dash — the receipt.
- **The keys are not the defect.** Both chord sets reach `cycle_level`; nothing
  intercepts them, because `panels::direction_of` matches only uppercase
  `H/J/K/L` and shift-arrows (`crates/codegg-tui/src/panels/mod.rs:377-402`).
- **The filter line is two defects.** The typed text is `Span::raw`
  (`:1438`), so it inherits the terminal default rather than the theme, and
  `mode_badge` is appended immediately after it (`:1440`), so the badge's column
  is the text's end and moves on every keystroke.
- **The verbs are a body line.** `:1527-1528` pushes `hint_line().render(0)` after
  a blank spacer, so the footer floats wherever the content ended. M002 fixes
  this for every dialog; M001 must not move it twice.
- **The rect is unmeasured.** `ModelDialog` has no `preferred_area` override, so
  `components/component.rs:286` applies 60×50 and `dialog_rect` clamps and centres
  it (`app/render.rs:3741`). The receipt shows the box near the full viewport.
  Do not treat the screenshot as the contract; measure first (roadmap D7).

## 4. Invariants that must not regress

- **I1 the ladder is always a subset.** `reasoning_options` remains the only
  derivation. The box may add presentation, never a label the capability did not
  publish and never a widened set.
- **I2 a fallback is marked.** `ReasoningOptionSet::fallback` exists precisely so
  a frontend that shows the known-label ladder says that it is a fallback
  (`crates/codegg-protocol/src/provider.rs:336-349`). Showing it unmarked is a
  regression in the opposite direction.
- **I3 selection still commits one durable write.** The reasoning travels in the
  same request as the model (`app/input.rs:88-117`); a second write is the defect
  that comment records.
- **I4 no literal colour.** Every span is theme-derived.

## 5. Scope

**In:** `crates/codegg-tui/src/components/dialogs/model.rs`; the request that
supplies the model list to the box; the badge and typed-text rendering; the
focused tests and the render snapshot.

**Out:** moving the hint to the frame (M002 owns it); the Configure tab; the
daemon's capability derivation; the advisor's reuse of this dialog (M005); any
change to `SessionSelectionLoad`.

## 6. Required production changes

**TUI — `components/dialogs/model.rs`**

- `ladder` returns `ReasoningOptionSet`, not `Vec<ReasoningMode>`:
  `reasoning_options(self.capabilities.get(bare_model_id(model_id)))`. The absent
  arm now returns the fallback rather than nothing.
- `has_ladder` and `cycle_level` read `.options`; `cycle_level` is unchanged in
  behaviour.
- `ladder_spans` paints the options in order, highlights the active one, and
  appends a muted `fallback` marker when `set.fallback`.
- The filter line: the typed text is a themed span; the badge is painted at a
  fixed column (a right-aligned span on the same line, or its own trailing
  segment after a pad to the frame's inner width). Choose whichever the M002
  frame makes stable, and assert the column.

**TUI — the model list handoff**

- The box must have the capability for every model it lists when it opens. Either
  open the box only after a `SessionSelectionLoad` completion is applied, or have
  the open path issue that load (or a narrower list request) and apply the
  response through `record_reasoning_capability`. One request, one application,
  generation-guarded as `ui_state.reasoning_request` already is.
- `set_models` may keep its `Vec<String>` signature if the map is filled
  separately and before the box paints; if it cannot be, change the handoff to
  carry the DTOs and state why in the doc comment.

## 7. Ordered work packages

**WP1 — the fallback arm.** Intent: one rule, obeyed. Change `ladder` to return
the option set and delete the empty-set equivalence. Acceptance: a unit test on an
empty map returns the known-label ladder with `fallback = true`, and a test on a
published capability returns exactly its labels with `fallback = false`.

**WP2 — supply the capability.** Intent: the box opens with the data it renders.
Acceptance: a test that opening `/models` in a session with no prior selection
load leaves every row with a ladder (fallback at minimum), and that a stale
response is dropped rather than applied.

**WP3 — the filter line.** Intent: a stable badge and a themed caret line.
Acceptance: a render-to-text test measuring the badge's start column with an empty
filter and with 24 typed characters asserts equality; the typed span's style is
`theme.foreground`.

**WP4 — measure the rect.** Intent: record what the box actually receives before
anyone resizes it. Acceptance: the measured `Rect` at 150×45 and at 190×60 is
recorded in the milestone's notes with the row/column arithmetic, and any
discrepancy against `component.rs:286` is recorded rather than explained away.

## 8. Failure, cancellation, restart, contention semantics

- A missing capability is the fallback, never an error and never an empty ladder.
- A capability response that arrives after the box closed is dropped; a second
  open re-derives from the map.
- An unreadable list leaves the previous `models` and map in place; the box shows
  the last known list rather than an empty one.

## 9. Compatibility and migration

None. No wire type changes, no storage, no catalog change. An older daemon that
publishes no capability yields the fallback ladder, which is the pre-capability
behaviour and is now marked as such.

## 10. Required tests

Focused (`crates/codegg-tui/src/components/dialogs/model.rs` unit tests):

- `an_absent_capability_renders_the_known_label_ladder_as_a_fallback`
- `a_published_capability_renders_exactly_its_labels`
- `the_badge_column_does_not_move_while_the_filter_grows`
- `the_typed_filter_uses_the_theme_foreground`
- `entering_a_level_commits_it_with_the_model_in_one_message`

Render: extend the existing `render_to_text` snapshot to include the ladder and
the fallback marker; the snapshot must fail if a row reverts to an em-dash.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib -- components::dialogs::model
cargo test -p codegg-tui --test tui_render
cargo test -p codegg-protocol --lib -- reasoning
cargo clippy -p codegg-tui -p codegg-protocol --lib --tests -- -D warnings
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/tui.md`: the `/models` section states the ladder rule (published
  labels, else the marked fallback) and the stable badge.
- `docs/tui.md`: the `/models` key list gains nothing new — the chords already
  exist — but the filter line's description changes.
- `CHANGELOG.md`: one entry naming the regression and its cause in one sentence.

## 13. Acceptance criteria (externally observable)

1. In a session whose model list came from a provider with published capabilities,
   each row lists those labels; Enter with a level highlighted carries it.
2. In a session with no published capability, each row lists the known-label
   ladder and says it is a fallback.
3. Typing a filter never moves the `NOR`/`INS` badge.
4. The typed filter is drawn in the theme's foreground.
5. `h`/`l` and Left/Right both change the highlighted level.

## 14. Stop conditions

- If supplying the capability requires a new daemon request rather than reusing
  an existing one, stop and report: that is a protocol change and belongs in a
  plan with its own authority review.
- If `reasoning_options` cannot express a case the receipt shows, stop and report
  the case rather than special-casing it in the dialog.
- If the measured rect contradicts `component.rs:286`, record it and continue; do
  not change sizing here.

## 15. Closure evidence required

A receipt at 150×45 showing a published ladder, a fallback ladder, a level
changed with `h` and with `→`, and the badge column unchanged after typing; the
focused test output; `verify.sh quick` exit 0; the clippy command exit 0.

## 16. Handoff notes

- `scripts/check_model_select_convergence.py` is **not** a gate: it is absent from
  `scripts/verify.sh` and from CI, and it reads `src/tui/app/input.rs`, a path that
  no longer exists in this tree. Do not cite it as evidence, and do not treat its
  green as covering this change. Whether it should be repaired and wired is a
  separate finding for the testing workstream.
- The receipt that opened this milestone is the owner's `/models` screenshot; the
  em-dash on both rows is the fallback path, not a missing label.
