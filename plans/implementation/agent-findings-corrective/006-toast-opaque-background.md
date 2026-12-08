# The toast's opaque background (A007)

Status: **ready**. Registered 2026-12-08.
Repository baseline: `a9260af2b` on `feat/auto-20261128-eff72923`.

Source record: the owner's acceptance document
`/Users/davidbowman/projects/screenshots/current_issues.md`, whose "What is
still open" list names the toast's missing background as not met. The defect
was exposed by A005's live panel lane and is recorded there as "the toast box
paints no background, so the sidebar bleeds through it".

Prior passes: `plans/implementation/agent-findings-corrective/001-p0-p3-corrections.md`
(A002), `.../002-second-report-reproduced-defects.md` (A003),
`.../003-third-report-corrections.md` (A004),
`.../004-provential-surface-corrections.md` (A005).

Applicable contracts: `architecture/tui.md` (the notification surface and the
frame's paint order), `docs/toast-disposition.toml` (what may become a
toast).

## 0. What this pass covers

| Origin | Claim | State on this tree |
|---|---|---|
| A005 panel lane | the toast box paints no background, so a docked column bleeds through it | reproduces: the toast's block carries a border style and no background style |

## 1. Adjudication

The defect is a missing style, not a paint-order problem.

- **The toast is painted last over the panels.** `App::render` paints the
  sidebar and the panels, then the toast, then the dialog, so the toast is
  already on top. Nothing is painted over it.
- **The toast's block sets no background.**
  `crates/codegg-tui/src/components/toast.rs::ToastManager::render` builds
  the box with `Block::default().borders(Borders::ALL).title(title).border_style(...)`
  and no `style`, so the interior cells keep whatever the column beneath
  painted. The border and the title are legible; the body is not opaque.
- **The rest of the tree already has the answer.** A dialog that must cover
  the frame gives its block a background —
  `crates/codegg-tui/src/components/dialogs/keybind.rs` and
  `.../dialogs/mcp.rs` both paint `Style::default().bg(theme.background)`.
  The toast floats over a docked column exactly as a dialog does, and takes
  the same answer.

## 2. Objective

A toast is a box: it paints an opaque themed background, so what stands
behind it cannot bleed through it.

## 3. Invariants that must not regress

- **The toast is still the only toast surface.** No new constructor, no new
  emitting site, and no change to `docs/toast-disposition.toml` — the
  manifest records what may *become* a toast, and this change adds none.
- **The toast is still transient and still transient only.** The duration
  table, the retention of the notification history and the live/history
  split are unchanged.
- **The toast still floats over the panels and under the dialog.** The paint
  order is unchanged; only the box's background changes.
- **The theme owns the colour.** The background comes from the theme, so a
  light theme paints a light toast and a dark theme a dark one.
- **The toast's text is unchanged.** The body keeps the theme's foreground.

## 4. Work packages

### WP-A — the toast box is opaque

`crates/codegg-tui/src/components/toast.rs::ToastManager::render` gives the
toast's block the theme's background, so the box's interior is painted
opaque before the message is drawn over it.

Acceptance evidence: a test that renders a toast over a painted background
and asserts the interior cell's background is the theme's, and that the
body's foreground is unchanged.

### WP-B — the contract says so

`architecture/tui.md`'s notification-surface section states that the toast's
box paints an opaque themed background, and the `tui` skill's source
verification names the symbols that enforce it. The skill corpus is at its
byte ceiling, so the skill's verification line is replaced rather than
extended.

Acceptance evidence: `python3 scripts/check_first_party_skills.py` passes
with the corpus no larger than it is.

## 5. Required verification

```bash
cargo test -p codegg-tui --lib --locked
python3 scripts/check_comment_budget.py
python3 scripts/check_first_party_skills.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
cargo fmt --check
scripts/verify.sh full
```

## 6. Acceptance criteria

- The toast's interior cell carries the theme's background, in both a light
  and a dark theme.
- A live frame shows a toast over a docked column with nothing bleeding
  through it.
- The toast's foreground, duration, retention and paint order are unchanged.
- No comment-budget ceiling is raised, no guard weakened, no test removed,
  narrowed or ignored.
- `scripts/verify.sh full` green on the closing commit.

## 7. Stop conditions

- The repair would need a new toast constructor, a new emitting site or a
  change to `docs/toast-disposition.toml`.
- The repair would move the toast's paint order.
- The skill corpus would have to grow to carry the rule.
- The full gate is red at baseline for a reason outside this plan: report it
  and keep the package landed rather than reverting a correct change.

## 8. Closure evidence required

- A dated block per package in
  `plans/closure/agent-findings-corrective/006-status.md` naming the commit
  and the test that proves the fix.
- The lane's receipt: the frame with the toast over the docked column.
- The registry row moved to `closing`, then `closed`, with the gate
  result.

## 9. Handoff notes

- The defect was recorded, not fixed, because the live lane that exposed it
  was proving a different surface. The z-order was checked before the style
  was: the toast is painted after the sidebar, so the bleed-through is a
  missing opaque background and not a paint-order bug.
- The fix is one style on one block. The interesting part is the proof: a
  buffer test that asserts the cell's background, not a render that does not
  panic.
