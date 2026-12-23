# TUI Surface Correctness and Usability Milestone M004 — Width, contrast and geometry correctness

Status: ready for handoff
Repository baseline: `06c339673`

Source roadmap: `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` §7 (M004)

Long-term requirements:

- `plans/000-long-term-specification.md` §4.4 — a frontend renders what it is given, including the theme it is given.
- `plans/000-long-term-specification.md` §4.6 — content is presented progressively, and a shortened string must still say what it shortened.
- `plans/000-long-term-specification.md` §4.7 — correctness before transparent magic: a diagnostic that overflows its budget is not a diagnostic.

Applicable ADRs: none, unless the grapheme-cluster item (§6.6) needs a new dependency — see its stop condition.

Primary class: invariant + polish

## 1. Objective

A measurement is in display columns, an elision fits the budget it was given, and no surface hardcodes a colour the theme owns. The audit recorded these cases: an elision helper that returns a string wider than its budget, a vertical motion that treats a byte offset as a display column, a file-name indent measured in characters, a toast body painted in a literal colour, a completion popup that pairs the selection background with the wrong foreground, two search paths whose cost grows with the size of what is searched on every keystroke, and a frame budget that does not clamp the claims it honours.

## 2. Why this milestone is ready

No hard dependency. Every item is inside a helper the crate already owns.

Interface dependencies are stable: the theme's own selection and text tokens, the width helpers the wrap engine uses, and the editor's search window bound. The one item that may need a decision is the grapheme-cluster measurement, because a correct implementation may need a dependency the workspace does not have.

## 3. Current implementation evidence

Read at baseline `06c339673`.

- **An elision helper exceeds its budget.** `wrap::elide_marked` truncates the string to the requested width and then appends a marker naming how many characters were dropped, so the returned string is wider than the width it was given. Its own doc says the truncation is not enough on surfaces where the string *is* the diagnostic — an approval dialog, an in-flight tool header — because a silently shortened command reads as the whole command. The helper's contract and its implementation disagree, and the surfaces it exists for are the ones that cannot afford the overflow.
- **Vertical motion counts bytes as columns.** `text_geometry::move_vertical` computes the target column as the difference between the offset and the line start — a byte count — and then applies it to the target line as a byte position. On text whose characters are wider than one column, the target column overshoots and a down-then-up movement does not return to where it started. The composer and the editor both delegate to this helper.
- **The composer has no goal-column memory.** The editor threads a remembered column through the same helper; the composer's vertical motion passes no goal, so moving down onto a short line and back up returns to the short line's column instead of the original. *This item was recorded by the audit's source reading and not re-read by the reviewer; the implementing agent must reproduce it before changing anything, and record it as not reproduced if it does not.*
- **A file name is measured in characters.** `file_icons::tree_indent` budgets the indent guide with the name's character count, and the function's own comment says that this under-counts a wide-character name and can leave the guide one column wider than the budget. *Also recorded by source reading and not re-read; reproduce before changing.*
- **A toast body is painted white.** `components::toast::ToastManager::render` styles the message with a literal white while the border and the title take their colours from the theme, so on a light theme the body can be unreadable. The rendering rule in this crate is that a render path reads the theme it is handed and never invents a palette.
- **The completion popup's selected row pairs the wrong colours.** `components::completion_overlay.rs` styles the selected row with the selection background and the primary foreground, while every other selection surface in the crate pairs the selection background with the theme's selection-text token through the theme's own helper.
- **Two search paths rescan everything per keystroke.** The editor's search line calls its search routine on every character and backspace, and the routine compiles the pattern and reads the search window — bounded at the window size, which is two mebibytes — on each call. The transcript's search clones and lowercases every part of the whole transcript on every query change. The crate's other per-frame paths are bounded and debounced; these two are not.
- **The frame budget honours claims it does not clamp.** `layout::LayoutConfig::plan_frame` clamps the tab, tasks and present claims against the rows left over after everything else, but computes the composer height from the prompt, todo and hint claims without clamping them, so on a short pane the composer can take rows the transcript's floor needed. The plan's own comment states the rule this breaks: a claim that does not fit yields, it never shrinks its neighbour.
- **A composer's byte reader differs from its sibling adapters.** `composer_text::ComposerText::byte_at` reads a byte without the character-boundary check that the string and document adapters perform, so the same offset can be answered differently by the composer and by the editor. *Recorded by source reading and not re-read; reproduce before changing.*
- **Multi-codepoint graphemes are measured per codepoint.** The wrap engine's word chunker and the composer's cell counter sum the widths of individual characters, so a joined emoji sequence or a regional-indicator flag measures wider than the terminal draws it, and the wrap engine breaks earlier than it should. *Recorded by source reading and not re-read; reproduce before changing.*

Not covered: the audit read the wrap, geometry, theme, icon and layout helpers; it did not read every width computation in the crate, and it did not exercise the desktop frontend, which has its own renderer.

## 4. Invariants that must not regress

- **A render path reads the theme it is handed** and never caches one; a theme change reaches an open box.
- **The shared wrap engines agree** with each other, and escape sequences stay atomic.
- **The composer's edit funnel stays the one funnel.** Every mutation still passes through the composer's own replace operation, so the selection and undo rules are unchanged.
- **The editor's undo model is untouched.** This milestone changes the search's cost, not the history.
- **A width is a display column** everywhere a string is measured against a column budget.
- **No new dependency** enters the workspace without an explicit decision.

## 5. Scope

### In scope

- The elision helper's width contract.
- The vertical-motion column unit, and the composer's goal-column memory.
- The file-name indent measurement.
- The toast body's colour, and the completion popup's selected-row colours.
- The editor's and the transcript's per-keystroke search cost.
- The frame budget's clamp of the prompt, todo and hint claims.
- The composer's byte reader's boundary check.

### Explicitly out of scope

- The narrow-terminal column budgets of the shipped surfaces, the empty states and the footers (M005).
- The dialog surfaces' input and hint defects (M001).
- The transcript's click and search *placement* (M002); this milestone changes the search's cost only.
- Any change to the theme palette, the light themes or the selection tokens themselves.

## 6. Required production changes

### 6.1 The elision helper keeps its budget

Two shapes are available:

- **Budget the marker.** Truncate to the width minus the marker's own width, so the returned string fits.
- **Return the parts.** Return the truncated text and the dropped count as a pair or a small struct, and let the caller render the marker in a column it controls.

The second shape is safer for the surfaces the helper exists for, because the caller can put the marker where it has room. The first is smaller. The milestone's default is the second, and the helper's callers are few enough to migrate.

### 6.2 Vertical motion measures the column it means

The helper takes and returns a display column, and the byte position is derived from it by walking the line's characters and accumulating their widths. The existing callers that pass a remembered goal column keep working; the ones that pass none get the current column, as the helper's doc already says.

### 6.3 The composer remembers the column it was aiming for

The composer stores a goal column for the duration of a vertical run, sets it on the first vertical step, clears it on any other caret change, and threads it through the same helper the editor uses. The editor's own behaviour is the model.

### 6.4 A name is measured in columns

The indent budget uses the crate's existing width function, which is already a dependency of the crate, rather than a character count.

### 6.5 The theme owns the colours

The toast body takes the theme's foreground or its own failure-state token; the completion popup's selected row uses the theme's selection-style helper, as the sidebar, the list painter and the chat browser already do.

### 6.6 Multi-codepoint graphemes

A cluster that the terminal renders as one glyph is measured as one glyph. Two implementations are possible: measure by extended grapheme cluster, or measure by the widest plausible width for the cluster. If the first is chosen and it needs a crate the workspace does not have, this is a dependency decision and it needs an ADR before it lands; if the second is chosen, it stays inside the current width crate. The milestone's default is the second, because it needs no new dependency and the difference is bounded.

*This item was recorded by source reading and not re-read; the implementing agent reproduces it first and records the reproduction as part of the closure.*

### 6.7 The two search paths stop rescanning

- **The editor's search.** The compiled pattern is reused across the keystrokes of one search line, and the scan is either debounced or incremental. The window bound and the truncation note stay exactly as they are.
- **The transcript's search.** The search borrows part text rather than cloning it, and the lowercased form is either borrowed from a cached copy or bounded. The match set's contents must not change: the same query must still find the same matches, in the same order.

### 6.8 The frame budget clamps every claim

The prompt, todo and hint claims are clamped against the same spare-row budget the other claims use, so the transcript's floor survives a short pane. The order is the one the plan's own comment states: the composer outranks the strips, so the strips yield first.

### 6.9 The composer's byte reader agrees with its siblings

The boundary check the string and document adapters perform is added to the composer's adapter, so the same offset is answered the same way by every adapter.

### 6.10 The guard

Add a guard that fails when a helper in the crate's width surface returns a string wider than the width it was given, and when a render path in the crate's components paints with a literal colour instead of a theme token. The guard carries a `--self-test` and is wired into `scripts/verify.sh`'s `run_guards()`.

## 7. Ordered work packages

1. **W1 — the elision contract.** The smallest and the one with the clearest test. Independent of everything else.
2. **W2 — the toast and popup colours.** Two files, independent.
3. **W3 — the frame budget's clamp.** Independent.
4. **W4 — the vertical column unit.** The helper first, then the composer's goal column.
5. **W5 — the indent measurement.** Independent, and small.
6. **W6 — the two search costs.** The editor's first (its bound and its truncation note are the sensitive part), then the transcript's.
7. **W7 — the composer's byte reader.** Independent and small.
8. **W8 — the grapheme clusters**, if reproduced. Last, because it may need a decision.
9. **W9 — the guard and the receipts.**

## 8. Failure, cancellation, restart, contention semantics

No task, lock or cancellation path changes. The editor's search keeps its own semantics: a pattern that matches nothing leaves the cursor where it was, and a search that cannot be resolved within the window still reports that the window was truncated.

The debounced editor search changes when results appear, not what they are. A user typing quickly sees the result settle rather than appearing on every character; the milestone's receipt must show that the final result is identical to the current behaviour.

## 9. Compatibility and migration

No public type changes and no wire changes. The elision helper's return type may change; its callers are inside the crate. The width helper's signature may change from a byte-based column to a display column; every caller is inside the crate and each must be re-checked, because a caller that was correct in bytes is wrong in columns.

## 10. Required tests

- **Unit:** the elided string's width never exceeds the budget it was given, for several widths and for a string that needs no truncation; vertical motion across mixed-width lines preserves the display column and returns to the origin column; the file-name indent fits its budget for a wide-character name; the composer's vertical run returns to the original column; the composer's byte reader answers a non-boundary offset the same way the string adapter does; the frame plan's viewport keeps its floor when the prompt claim is large; the editor's search finds the same matches as before the change, including the truncation note.
- **Existing families:** `cargo test -p codegg-tui --lib` and the `tui_render` family pass unchanged.
- **Live receipt (`tui-test`, required):** a toast and the completion popup under the light theme, showing the body text readable; the editor's search line over a large file, showing the result settling and the match list identical to the baseline. At 80x24, 150x45, and the light theme at 150x45.
- **Anti-vacuity:** the guard's `--self-test` injects an over-budget elision and a literal colour in a render path, and must fail on both.

## 11. Required verification commands

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
python3 scripts/check_tui_width_and_theme_ownership.py --self-test
python3 scripts/audit_legibility.py --check
scripts/verify.sh quick
```

## 12. Documentation updates

- `docs/tui.md`: the search's settling behaviour, if it changes, and the vertical-motion behaviour that a user can observe.
- `architecture/tui.md`: the width and theme rules gain the elision-budget clause and the display-column clause, with the paired skill at `.opencode/skills/tui/SKILL.md` updated in the same change.
- `plans/registry.md`: the milestone moves to active when work begins.

## 13. Acceptance criteria

- An elided string never exceeds its width budget.
- Vertical motion on wide text keeps the display column and returns to the origin.
- A wide-character file name does not overflow its indent budget.
- A toast body is readable under the light theme.
- The completion popup's selected row uses the theme's selection text.
- The editor's and the transcript's searches find the same matches they find today, without rescanning everything per keystroke.
- A short pane with a large composer claim keeps the transcript's floor.
- The guard is wired, self-testing, and fails on an injected violation.

## 14. Stop conditions

Report rather than improvise when:

- The grapheme-cluster fix needs a new workspace dependency. That is a dependency decision and it needs an ADR before it lands.
- The elision helper's callers include a surface outside this crate's ownership, so the return-type change cannot be made unilaterally.
- The editor's search debounce changes which matches the search reports, rather than only when they appear.
- The transcript's search cannot borrow part text without a change to the message type the daemon sends, which would make it a protocol change and therefore out of scope here.
- The frame budget's clamp would change the composer height on a normal pane. Only a short pane may change.

## 15. Closure evidence required

A closure record at `plans/closure/tui-surface-correctness-and-usability/004-status.md` with: the requirement-to-evidence matrix over §13; the code fixes with their symbols; the reproduction result for each item the audit recorded without a re-read, including the ones that did not reproduce; the guard's output and self-test output; the live receipt files; the invariant review; the unresolved findings; and the roadmap and registry dispositions.

## 16. Handoff notes

- Three items in this milestone are recorded from source reading alone. Reproduce each before changing it, and record the reproduction — a plan that says "reproduce first" is not permission to change behaviour on the strength of the plan.
- The elision helper's callers are the approval and tool-header surfaces; changing its return shape is the safest fix, and the approval surface is the one to check twice.
- The editor's search is the crate's most-used per-keystroke path, so its behaviour parity matters more than its speed-up.
- The theme change is the one that a light-theme receipt must prove; a dark-theme capture is not evidence.

## Source verification

Verified 2026-12-03 against `06c339673`: `wrap.rs`, `text_geometry.rs`, `composer_text.rs`, `@components/toast.rs`, `@components/completion_overlay.rs`, `@components/editor.rs`, `@commands/editor.rs` and `@layout.rs` were read directly. The items marked "not re-read" in §3 were not read by the reviewer and are marked so again here. No `cargo` command was run for this plan.
