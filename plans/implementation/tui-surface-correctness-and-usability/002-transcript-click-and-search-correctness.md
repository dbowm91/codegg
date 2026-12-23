# TUI Surface Correctness and Usability Milestone M002 — Transcript click and search correctness

Status: ready for handoff
Repository baseline: `06c339673`

Source roadmap: `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` §7 (M002)

Long-term requirements:

- `plans/000-long-term-specification.md` §4.4 — the frontend renders the projection; what the user points at is the frontend's own resolution of a rendered row.
- `plans/000-long-term-specification.md` §13 — the TUI is a projection of daemon state, so a row that carries no part is a row with nothing to act on.
- `plans/000-long-term-specification.md` §4.6 — progressive disclosure: a collapsed disclosure is one row.

Applicable ADRs: none.

Primary class: invariant + capability

## 1. Objective

A click resolves the row under the pointer, and a transcript search lands on and highlights the match it names. The audit recorded three defects in that path: a row that belongs to no expandable part resolves to the next part, a search match scrolls to a row that is not the match, and the search chrome shifts the painted rows without shifting the rows the click path resolves.

## 2. Why this milestone is ready

No hard dependency. The transcript's row model, its layout cache and the click dispatch are frontend-local and already have a test family.

Interface dependencies are stable: the row-offset contract between `components::messages::layout::MessageLayoutCache` and `components::messages::MessagesWidget`, and the click target resolution in `App::on_click`. Neither moves in this milestone; both are corrected to agree with each other.

## 3. Current implementation evidence

Read at baseline `06c339673`.

- **A gap row resolves to the next part.** `MessageLayoutCache::find_part_at_line` binary-searches the recorded part offsets for the first entry whose end is past the target, then returns that entry. It never checks that the entry's start is at or before the target, so a row that lies in a gap between two recorded ranges resolves to the following part. The function's own doc says it returns `None` when the row belongs to no expandable part — prose, a timestamp, a separator. The sibling lookup, `MessageLayoutCache::find_message_at_line`, is safe because the message offsets partition the rows contiguously; the part offsets do not, because prose between parts is not part of any range.
- **The search scrolls to a row computed in the wrong unit.** `MessagesWidget::search` records each match with `line_in_msg`, the count of newline characters before the match inside the raw part text — a count of *logical* lines. `MessagesWidget::scroll_to_current_search_match` adds that count to `MessageLayoutCache::get_offset`, which is an index of *rendered* rows, so the two units are added together. A match on a later line of a part, or in any part after the first, lands on the wrong row.
- **Only a first-line match is highlighted.** `highlighted_first_row` returns `None` when `line_in_msg != 0`, with a comment saying that only the first rendered line is highlighted for now, and it compares the match's byte offsets against the accumulated *display width* of the first rendered row. A match that is not on the part's first logical line is therefore never highlighted, and a match whose byte offsets exceed the display width is dropped even when it is on the first line.
- **The search chrome shifts the rows but not the resolution.** The renderer reserves two rows for the search bar and takes them off the top of the message area, and the widget's visible height accounts for them. The two viewport helpers, `MessagesWidget::select_at_viewport_line` and `MessagesWidget::part_at_viewport_line`, add the scroll position to a viewport-relative line without subtracting the chrome. The click dispatch in `App::on_click` computes the row relative to the frame plan's viewport rect, which contains the chrome. While a search is open, every click therefore resolves about two rows below the row under the pointer.

Not covered: the audit read the row builder, the layout cache and the click path; it did not exercise the delegated subagent view, which has its own anchor and scroll model, nor the chat panel's browser, which has its own cursor.

## 4. Invariants that must not regress

- **One row producer.** `MessagesWidget::build_message_rows` remains the only thing that turns a message into rows, and every scroll offset derives from what it emits.
- **A collapsed disclosure is one row.** No preview row and no extra hint appears while a disclosure is collapsed.
- **A row that carries no part stays unowned.** The fix must not make prose rows claim a disclosure so that a click always has an effect.
- **The click path keeps one owner per row.** A row resolves to the part that owns it — a tool call's rows to the tool call, a reasoning block's rows to the reasoning block — and never to the message as a whole.
- **The transcript's row cache stays the source of truth.** The fix must not add a second row model beside the layout cache.

## 5. Scope

### In scope

- The part-offset lookup's range check.
- Where a search match scrolls to, and where it is highlighted.
- The offset between the rendered rows and the rows the click path resolves, while a search is open.

### Explicitly out of scope

- The cost of the search itself — the per-keystroke clone and scan of every part (M004). This milestone fixes where a match lands, not how long the search takes.
- The delegated subagent view's anchor and scroll model.
- The chat panel browser's cursor and scroll.
- The transcript's row builder, which the audit found consistent.

## 6. Required production changes

### 6.1 A part lookup answers the range it was asked about

The lookup must return a part only when the target row lies inside that part's recorded range. A row outside every range resolves to nothing, which is what the function already promises.

### 6.2 A match lands on the row that is painted

The match's position must be resolved against the rendered row model, not by adding a logical-line count to a rendered offset. Two shapes are available and the milestone asks before choosing, because the choice decides whether a highlight can ever disagree with a painted row:

- **Index the rendered rows.** The row builder records, per part, the rendered-row offset of each logical line it painted; a match resolves through that index. The highlight then comes from the same row that was painted, so the two cannot disagree.
- **Re-derive the offset.** The match's rendered row is computed from the painted rows at search time, by walking the part's rendered lines and matching the logical line and the byte offset within it.

The milestone's default is the index, because it makes the highlight and the scroll the same fact. The second shape is acceptable if the owner prefers a smaller change.

### 6.3 A highlight covers the match it names

A match on a later line, or on a wrapped line, is highlighted where it is. The byte offsets must be compared against the *byte* positions of the rendered row's spans, not against their display width, so a match inside multi-byte text is found.

### 6.4 The rendered rows and the resolved rows are the same rows

The chrome the renderer reserves must be subtracted by the resolution helpers, or the helpers must receive the content area the renderer used. The two must not each know about the chrome separately — one shared constant or one shared accessor, so the render path and the click path cannot disagree.

### 6.5 The guard

Add a guard that fails when the transcript's viewport resolution does not account for the chrome the renderer reserves, and when the part-offset lookup can return a range that does not contain the target row. The second check is a source-level pattern check on the lookup's range validation; the first is a check that the chrome constant is consumed by both the render path and the resolution path. The guard carries a `--self-test` and is wired into `scripts/verify.sh`'s `run_guards()`.

## 7. Ordered work packages

1. **W1 — the part-offset range check.** The smallest item and the one with the clearest test. Independent of everything else.
2. **W2 — one chrome constant.** The render path and the resolution helpers read one value. Small, and it removes the class before the search fix lands.
3. **W3 — the match's rendered row.** The decision above, its implementation, and the highlight derived from it.
4. **W4 — the highlight's byte comparison.** Independent of W3's shape once the row is known.
5. **W5 — the guard and the receipts.**

## 8. Failure, cancellation, restart, contention semantics

No task, lock or cancellation path changes. The transcript's cache is invalidated by the existing mechanisms when the message set changes, and this milestone adds no new invalidation trigger: the search's own invalidation already exists.

A search that matches nothing leaves the cursor where it was, which the current code already guarantees and this milestone must preserve.

## 9. Compatibility and migration

No public type changes and no wire changes. The layout cache's recorded ranges gain no field if the index shape is chosen; if the index shape is chosen, the cache's invalidation must cover it, because a stale index would send a match to a row the builder no longer paints.

## 10. Required tests

- **Unit:** a target row in the gap between two part ranges resolves to no part; a target row inside a part range resolves to that part; a match on a later logical line scrolls to the row that paints it; a match inside multi-byte text is highlighted; a click while the search bar is open resolves the row under the pointer; a search with no matches leaves the scroll position unchanged.
- **Existing families:** `cargo test -p codegg-tui --lib` and the `tui_render` family pass unchanged. A snapshot that changes is the defect unless this plan said so.
- **Live receipt (`tui-test`, required):** a transcript with a reasoning block and a tool call in one message, clicked on the prose row between them, showing that no disclosure toggles; a search for a term on a later line of a wrapped paragraph, showing the viewport landing on the match and the match highlighted; the same search with the search bar open and the pointer on a row. At 150x45; the row-resolution defects are width-independent.
- **Anti-vacuity:** the guard's `--self-test` injects an unchecked part lookup and a chrome constant consumed by only one of the two paths, and must fail on both.

## 11. Required verification commands

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
python3 scripts/check_tui_transcript_row_ownership.py --self-test
python3 scripts/audit_legibility.py --check
scripts/verify.sh quick
```

## 12. Documentation updates

- `docs/tui.md`: the search behaviour — that a match is highlighted where it is, and that a click on a prose row does nothing because there is nothing there.
- `architecture/tui.md`: the transcript section gains the rule that a row resolves to the part that owns it and that the rendered rows and the resolved rows are the same rows, with the paired skill at `.opencode/skills/tui/SKILL.md` updated in the same change.
- `plans/registry.md`: the milestone moves to active when work begins.

## 13. Acceptance criteria

- Clicking a prose row between two disclosures toggles nothing.
- Clicking a tool call's row toggles that tool call.
- A search for a word on a later line of a paragraph scrolls to the row that paints the word.
- That word is highlighted there.
- With the search bar open, clicking a row acts on the row under the pointer.
- The guard is wired, self-testing, and fails on an injected violation.

## 14. Stop conditions

Report rather than improvise when:

- The rendered-row index cannot be invalidated safely — a stale index would point a match at a row the builder no longer paints, and that is worse than the current defect.
- Fixing the highlight requires re-shaping the row builder's output, which is the transcript's one row producer.
- The chat panel browser and the main transcript disagree about what a match row is, which would make one index wrong for both.
- The chrome offset turns out to be owned by a frame-plan value rather than the widget, in which case the shared accessor belongs to the frame plan and this milestone's scope widens.

## 15. Closure evidence required

A closure record at `plans/closure/tui-surface-correctness-and-usability/002-status.md` with: the requirement-to-evidence matrix over §13; the three code fixes with their symbols; the decision taken for the match's rendered row; the guard's output and self-test output; the live receipt files; the invariant review; the unresolved findings; and the roadmap and registry dispositions.

## 16. Handoff notes

- W1 and W2 are independent of the search work and can land first or in parallel.
- The search fix must not regress the search's existing behaviour: a match that is not found leaves the view where it was, and the search bar's own keys keep working.
- The per-keystroke cost of the search is M004's; do not absorb it here, and do not re-land it there.
- Re-verify the symbols before editing: the transcript module is large and has moved.

## Source verification

Verified 2026-12-03 against `06c339673`: `components/messages/layout.rs`, the search, scroll and highlight paths in `components/messages.rs`, and the click dispatch in `app/mod.rs` were read directly, and the live captures in `/tmp/tui-review-shots` were read as text dumps. No `cargo` command was run for this plan; every verdict is source-reasoned.
