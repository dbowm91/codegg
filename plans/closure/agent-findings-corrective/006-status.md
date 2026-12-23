# Closure evidence: agent-findings corrective A007 — Closure Status

Status: **closed**
Source implementation plan: `plans/implementation/agent-findings-corrective/006-toast-opaque-background.md`
Source subsystem roadmap: `plans/subsystems/agent-findings-corrective-addendum.md`
Repository baseline reviewed: `7983b4165` (branch `feat/auto-20261128-eff72923`)

## 1. Executive finding

The claim was that the toast box paints no background, so a docked column
bleeds through it. The defect is a missing opaque background and not a
paint-order problem: the toast is painted after the panels, so it is
already on top.

Both of the two work packages are met, and the way they are met is the
finding of this pass. **A background style alone is not an opaque box.**
ratatui 0.30.2's `Block::render` calls `buf.set_style(area, self.style)`
over the block's area, which recolours the cells it covers and keeps their
symbols — and the theme's background is the Session panel's background, so
the recolour changed nothing a reader could see. The committed style-only
repair was therefore a visual no-op in the live theme, and the live frame
it produced still showed the panel's text inside the toast.

The repair is `ratatui::widgets::Clear` over the toast's own area, drawn
before the toast. `Clear` resets every cell it covers, so the box's
interior holds only the toast's own characters.

## 2. Requirement-to-evidence matrix

| WP | Requirement | Evidence | Status |
|---|---|---|---|
| A | The toast box is opaque | `crates/codegg-tui/src/components/toast.rs::ToastManager::render` renders `Clear` over each `toast_area` and then draws the toast over it. Test: `the_toast_box_paints_an_opaque_theme_background` renders a toast over a marked background and asserts the covered cell holds a space, carries the theme's background, and that a cell outside the box still holds the marker. | Met |
| B | The contract says so | `architecture/tui.md`'s notification-surface section states that the toast's box is opaque and that the clear is what makes it so; the `tui` skill's source verification names `ToastManager::render` and `Clear`. | Met |
| — | A live frame shows a toast over a docked column with nothing bleeding through it | The lane's receipt is `plans/closure/agent-findings-corrective/receipts/a007-toast-lane-20261208T063554Z.json`, with the before and after frames beside it. The measurement is in §4. | Met |

## 3. Production implementation evidence

The production change is one line in
`crates/codegg-tui/src/components/toast.rs::ToastManager::render`, before
the toast's paragraph is drawn:

```rust
frame.render_widget(Clear, toast_area);
frame.render_widget(paragraph, toast_area);
```

`Clear` is applied to each `toast_area`, not to the whole banner rect,
so the rows between two mounted toasts keep whatever the panel painted
there.

The test's change is a fixture, not a weakened assertion. The old fixture
rendered the toast into an empty buffer, so it could not tell an opaque
box from a transparent one that happened to sit on the theme's own
background. The new fixture paints a marker across every row first, then
renders the toast over a forty-column box, and asserts three things: the
cell the box covers holds a space rather than the marker, that cell
carries the toast's own background, and a cell outside the box still holds
the marker. The two original assertions — the interior's background and
the body's foreground — are unchanged.

## 4. Verification executed

```
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked -- the_toast_box_paints_an_opaque_theme_background
                                                            # 1 passed, 0 failed
python3 scripts/check_comment_budget.py                      # all checks pass
python3 scripts/check_first_party_skills.py                  # all checks pass
python3 scripts/check_test_assertion_quality.py              # all checks pass
python3 scripts/check_test_duplication.py                    # all checks pass
python3 scripts/check_toast_disposition.py                   # 524 sites across 55 files
cargo fmt --check                                           # clean
```

The closing gate is **owed, not claimed**: `scripts/verify.sh full` has not
been run on the commit that carries this record, and the results above are
the ones this record asserts. The gate's outcome is added here as a dated
block once it is measured on this tree, and it is not inherited from an
earlier commit.

The live lane is
`plans/closure/agent-findings-corrective/receipts/a007-toast-lane-20261208T063554Z.json`,
with the before frame, the after frame and the frame's text dump beside
it. It ran in an isolated home and daemon home under `/private/tmp`,
against a binary built from this tree, on
`opencode_go/deepseek-v4.1-flash`.

**The lane's answer cannot be the prompt's own text.** The prompt asked
for the two parts PINE and 42 joined by a hyphen, so the answer
`PINE-42` is a string the prompt does not contain. The frame carries it
on the transcript's own line, and the Session panel reads `SPEED (TURN)
12 tok/s`, so the turn ran to completion before the toast was raised.

**The measurement.** The cell capture was read for every mounted toast,
identified by its top border, and the cells inside the box's interior
(columns 91 to 148) that fall inside the Session panel's span (columns
121 to 148) were counted when they carry one of the panel's own separator
glyphs — the middle dot and the en dash.

| Capture | Cells carrying a panel separator glyph inside a toast box |
|---|---|
| before (style-only) | **8** |
| after (`Clear`) | **0** |

In the before capture the info toast's interior carried the panel's own
`out -`, `run 2s` and `read - . write - . new -` fragments inside its
border. In the after capture no mounted toast carries any of them.

**The panel is not hidden.** Where no toast covers, the panel still paints:
the same capture reads the panel's own CONTEXT, SPEED and CACHE rows
below the toast. The repair covers the toast's area; it does not remove
the panel.

## 5. Invariant review

- The toast is still the only toast surface. No new constructor, no new
  emitting site, and `docs/toast-disposition.toml` is unchanged.
- The toast is still transient, and only transient. The duration table,
  the retained history and the live/history split are untouched.
- The paint order is unchanged; only the box's own area is cleared.
- The theme owns the colour, so a light theme paints a light toast and a
  dark theme a dark one.
- The toast's text is unchanged; the body keeps the theme's foreground.
- No guard was weakened and no test was removed, narrowed or ignored.
- The comment budget was not raised: the corpus is at
  142720/142769 comment lines and 1274480/1274482 comment words.
- Every lane used an isolated `HOME` under `/private/tmp`.

## 6. Source verification

2026-12-08 — the two work packages, the regression test, the two
contract surfaces and the lane were checked on this tree. The plan is
`plans/implementation/agent-findings-corrective/006-toast-opaque-background.md`,
the contract is `architecture/tui.md`, the skill is
`.opencode/skills/tui/SKILL.md`, and the lane's receipt is named in §4.

## 7. Closing gate amendment — 2026-12-08

The §4 statement that the closing gate was owed is superseded by this measured result. `scripts/verify.sh full` on `f308a03b2239df1425a3814f8f0ab311b2e18d41` ended with `GATE_EXIT=0` and `Full verification passed.`; the log is `/private/tmp/gate-full-f308a03b.log`.

- Nextest workspace sweep: **18,859 passed, 12 skipped** in 417.290 s.
- Bounded feature pass: **5,666 passed, 5 skipped** in 88.761 s.

The implementation and test-fixture tree passed the required closing gate; these dated closure-record and registry edits do not change code. No unresolved high- or medium-severity finding remains. A007 is **closed**.

Registry unblock audit: no other registered plan depends on A007, so this closure unblocks nothing.
