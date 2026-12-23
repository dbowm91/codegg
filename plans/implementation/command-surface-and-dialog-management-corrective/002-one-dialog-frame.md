# Command Surface and Dialog Management M002 — one dialog frame

Status: closed (after M001)
Repository baseline: `0dd6274e0` (2026-12-01)

Source roadmap: `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` §7 M002

Long-term requirements:

- `plans/000-long-term-specification.md` §4.6 (Progressive disclosure).

Applicable ADRs: none. This milestone makes the tree obey a contract it already
documents; it introduces no boundary and no protocol.

Primary class: **invariant + polish**.

## 1. Objective

One shape for every modal: the outer edge, the title and the hint come from
`Section`; the hint sits on the bottom edge; the height follows the content. A
guard fails when a dialog goes back to painting its verbs as a body line.

## 2. Why this milestone is ready

- The primitive exists and is tested: `Section::draw` paints `Block` with
  `Borders::ALL` and `title_bottom(chrome_title(hint))`
  (`crates/codegg-tui/src/components/section.rs:130-218`), with the unit test
  `a_hint_sits_on_the_bottom_edge`.
- The written contract already says so: `architecture/tui.md`'s dialog-frame
  section states the outer frame always comes from `Section`, that `focused`
  decides colour only, and that `draw`/`inner` answer the inset so no dialog
  re-derives it.
- The one open question is closed: the owner decided on 2026-12-01 that the hint
  sits on the bottom border (roadmap D8), so the target shape is not a judgement
  call an implementer has to make.
- The sizing seam exists: `dialog_size::preferred_rows(available, rows)`
  (`crates/codegg-tui/src/components/dialog_size.rs:38`) and
  `Section::owned_height(n)`, already used by `dialogs/question.rs:394` and
  `dialogs/info.rs:388`.

## 3. Current implementation evidence

- **No modal uses the hint.** A tree-wide search for `.hint(` finds only
  `dialogs/plan.rs:122` and a middle box inside `dialogs/question.rs:304-306`.
  Every other modal appends its verbs as an ordinary `Line` after a blank spacer:
  `dialogs/model.rs:1527-1528`, `dialogs/agent.rs:219`, `dialogs/mcp.rs:275`,
  `dialogs/theme.rs` (footer at `:268-275`), `dialogs/session.rs:1482`,
  `dialogs/help.rs:590`/`:621`, `dialogs/plugin.rs:137`/`:143`,
  `dialogs/connection_selection.rs:459`.
- **Two dialogs hand-roll the edge**, so they bypass the focus policy and the
  Title-Casing rule: `commands/worktree_picker.rs:501` and
  `app/render.rs::render_project_picker`. Both paint `Block` with
  `theme.border` and a literal `" Worktrees "` / `" Project Picker "` title,
  while `Section` would paint `theme.primary` when focused and case the title.
- **One dialog is a recorded exception.** `dialogs/permission.rs:134` builds its
  own frame because its title row carries a right-aligned risk badge; the missing
  primitive is registered in `plans/registry.md` under Deferred unregistered
  product work as *A `Section` title adjunct*.
- **Sizing is a per-component default.** `components/component.rs:286` gives 60×50
  to every dialog that does not override `preferred_area`; only six do
  (`question.rs:394`, `project_picker.rs:61`, `goto.rs:154`, `import.rs:307`,
  `confirm.rs:54`, `info.rs:388`). `dialog_rect` clamps and centres whatever it is
  handed (`app/render.rs:3741`).
- **The snapshot tests lock the deviation in.** Per-dialog `render_to_text`
  snapshots assert the body-line footer, so they will need to change with the
  frame — they are part of the work, not a check on it.

## 4. Invariants that must not regress

- **I1 one producer.** No dialog constructs a `Block` for its own outer edge. The
  one exception is named in the guard with a reason, and the list may only
  shrink.
- **I2 the hint is chrome, not content.** It is painted by the frame, never
  counted as a body row and never scrolled away.
- **I3 the title is a label, not data.** `Section` trims, strips a caller marker
  and Title-Cases it; a title that is data uses `Section::verbatim`.
- **I4 the marker is the host's.** `Section` never paints the focus `●`; a modal
  reads as focused through colour.
- **I5 no dialog loses a verb.** Moving a hint from a body line to the edge must
  keep every gesture the body line named.

## 5. Scope

**In:** every `DialogType` rendered through `FocusManager`, the two `App`-painted
pickers, their snapshot tests, and a new guard.

**Out:** changing any dialog's rows, keys or lifecycle; the desktop renderer; a
`Section` title adjunct for `permission.rs` (that is the registered deferred
item, and this milestone leaves permission as the recorded exception); any change
to `dialog_rect` or to `clamp_area`.

## 6. Required production changes

**One rule, applied per dialog.** Each dialog's render function keeps its
`Section::new(<title>, theme).focused(true)`, deletes the trailing blank plus the
footer `Line`, and passes the same `HintLine` to `.hint(&hint.render(0))`. The
hint string is built from the same `HintLine` the body used, so no verb is
dropped.

**The two `App`-painted pickers.** `commands/worktree_picker.rs` and
`app/render.rs::render_project_picker` adopt `Section` for the edge and the title
and `.hint` for the footer. Their rows, keys and state stay exactly as they are.

**Height follows content.** A dialog whose body row count is known at paint time
returns `dialog_size::preferred_rows(available, Section::owned_height(n))` from
`preferred_area`, as `question.rs` and `info.rs` already do. A dialog with live,
scrolling content keeps `legacy_height` as its floor and does not shrink below it.

**A guard.** `scripts/check_dialog_frame_conformance.py`:

- every dialog render function that references a `HintLine` must also call
  `.hint(`;
- no dialog render function may push a `Line` built from `hint_line().render(` or
  from a `HintLine` variable;
- no dialog module may construct `Block::default().borders(` for its outer edge;
- the exception manifest (`docs/dialog-frame-exceptions.toml`) names each
  remaining hand-rolled edge with its reason, and fails on a stale entry;
- `--self-test` injects each defect and proves the guard rejects it.

## 7. Ordered work packages

**WP1 — the guard first.** Intent: the rule is mechanical before it is applied, so
the work cannot stop halfway and call itself done. Acceptance: with every current
deviation still present, the guard reports every one of them; `--self-test` exits
0.

**WP2 — the simple modals.** Model, Agent, Mcp, Theme, Session, TaskView: delete
the body footer, add `.hint`. Acceptance: each dialog's snapshot shows the hint on
the bottom border and no blank row where it was.

**WP3 — the stacked modals.** Help, Question, Info/Cost/Usage, Plugin: collapse
the inner footer box into the outer edge's hint where the footer box existed only
to hold verbs. Where a middle box carries its own hint (`question.rs:304`), leave
it and record why. Acceptance: the dialog keeps every verb and one fewer box.

**WP4 — the two pickers.** Worktree and project pickers adopt `Section`. Acceptance:
the focused border is `theme.primary`, the title is Title-Cased from a label, and
the footer is on the bottom edge.

**WP5 — sizing.** Content-derived height for the fixed-content dialogs, with
`legacy_height` as the floor for live ones. Acceptance: a 150×45 receipt shows no
dialog with a full-height empty middle where it has three rows of content.

**WP6 — shrink the exception list.** Only `permission.rs` remains, with the
deferred title-adjunct item named as the reason.

## 8. Failure, cancellation, restart, contention semantics

Not applicable: presentation only, no durable state, no concurrency.

## 9. Compatibility and migration

None. No wire, storage or catalog change. The one visible delta is that a footer
currently painted on an inner row moves to the bottom border — the worktree
picker's footer is the one the owner's receipt will show differently (see §16).

## 10. Required tests

- Per dialog: a `render_to_text` assertion that the hint text appears on the row
  immediately inside the bottom edge, and that no body row contains it.
- `Section` already asserts placement; do not duplicate it per dialog.
- The guard's `--self-test`.
- A test that the worktree picker's focus colour is `theme.primary`, not
  `theme.border`.

## 11. Required verification commands

```bash
python3 scripts/check_dialog_frame_conformance.py
python3 scripts/check_dialog_frame_conformance.py --self-test
python3 scripts/check_no_hardcoded_selection_colours.py
cargo test -p codegg-tui --lib -- components::dialogs
cargo test -p codegg-tui --test tui_render
cargo clippy -p codegg-tui --lib --tests -- -D warnings
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/tui.md`: the dialog-frame section gains the two rules the tree
  was not following — the hint is on the bottom edge, and the height is
  content-derived — and names the guard.
- `docs/tui.md`: any per-dialog key list whose footer moved is otherwise unchanged.
- `docs/comment-budget.toml`: re-bank if the additions exceed a ceiling; do not
  raise a ceiling silently.

## 13. Acceptance criteria (externally observable)

1. Every modal's verbs are on its bottom edge.
2. No modal paints its own outer edge except the recorded `permission.rs`
   exception.
3. The worktree and project pickers take their border and title from the
   focus policy.
4. A dialog with three rows of content is not 60×50.
5. The guard fails on an injected body-line footer and on an injected hand-rolled
   edge.

## 14. Stop conditions

- If collapsing a footer box removes a surface the user can still act on (a
  selectable row, a button), stop and report rather than deleting it.
- If a dialog's hint does not fit the bottom edge at the minimum dialog width,
  use `HintLine`'s own truncation and record the dropped verb; do not widen the
  box.
- If `permission.rs` cannot be left alone without breaking a test, stop: the
  title adjunct is a separate registered item.

## 15. Closure evidence required

A 150×45 receipt per dialog family showing the hint on the edge; the guard's
output before and after; the guard's `--self-test`; `verify.sh quick` exit 0.

## 16. Handoff notes

- **The footer placement is decided.** The owner chose the bottom **border** on
  2026-12-01 (roadmap D8), so `Section::hint` is the only mechanism and no
  footer-row helper is written. The accepted consequence is that the `/worktree`
  box's footer moves down one row, from the last inner row to the border — the one
  visible change to the surface the owner named as the example.
- **The receipt is not the contract in two other ways as well.** That box paints a
  hand-rolled `Block` with `theme.border` and a literal `" Worktrees "` title; M002
  moves it to `Section` so the focus colour and the Title-Casing rule apply.
- The `App`-painted pickers are a deliberate second render path (they read
  `App`-owned rows). Do not move their rows into the dialog; only the edge moves.
- **Width is out of scope and D7 is open.** `preferred_rows` keeps the legacy
  60% width (`components/dialog_size.rs:38-46`), so this milestone changes heights
  only. The width `/models` is actually drawn at and the width the receipt shows
  disagree (roadmap D7), and no dialog widens until the owner answers — a
  screenshot is not a measurement.
