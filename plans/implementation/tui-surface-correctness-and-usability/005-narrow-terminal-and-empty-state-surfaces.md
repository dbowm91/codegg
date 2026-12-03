# TUI Surface Correctness and Usability Milestone M005 — Narrow-terminal and empty-state surfaces

Status: ready for handoff
Repository baseline: `06c339673`

Source roadmap: `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` §7 (M005)

Long-term requirements:

- `plans/000-long-term-specification.md` §4.6 — progressive disclosure; a surface with nothing to show says what it has and what to do.
- `plans/000-long-term-specification.md` §4.7 — correctness before transparent magic: a chrome row that splices into the text beneath it is not chrome.
- `plans/000-long-term-specification.md` §25 — TUI target behavior; the conceptual hierarchy is normative, and the terminal is where the user actually reads it.

Applicable ADRs: none. The empty-state wording is a copy decision for the owner (D1), not an architectural one.

Primary class: capability + polish

## 1. Objective

The shipped binary stays usable at 80x24, and a surface with nothing to show says so. A live pass at 80x24, 150x45 and 240x45 recorded these cases: a description column crushed to two-character stubs, a footer clipped mid-word, box titles clipped to two letters, three boxes that render as an empty bordered frame, two commands that answer nothing at all, a transient banner that splices into the text beneath it, a notification surface that draws into the sidebar, an error line and a footer clipped mid-word in a box at a generous width, and a key-notation inconsistency between surfaces.

## 2. Why this milestone is ready

No hard dependency, and no daemon, protocol or storage change.

Interface dependencies are stable: the dialog frame contract and the hint vocabulary already own the footer, and the surfaces themselves already exist. The milestone changes what a surface says and how it budgets its columns, not which surfaces exist.

This milestone must not be in flight with M001 against the same dialog module: both touch how a dialog's chrome is composed.

## 3. Current implementation evidence

Recorded by a live pass at 80x24, 150x45 and 240x45 against the installed release binary built from baseline `06c339673`, in an isolated lane, with the captured text dumps and images kept outside the repository. The owner's daemon was never contacted.

- **The agents roster's description column is unreadable at 80x24.** Every row's description renders as a two-character stub, and the thirty seeded rows are indistinguishable because their descriptions share a prefix. At 150x45 the same surface renders full descriptions, so this is a narrow-width column budget, not a data problem. The footer of the same box is clipped mid-word.
- **Three boxes render as an empty bordered frame.** The context, cost and usage boxes paint a title and an empty body, followed only by the close and scroll verbs. The sessions box says that no sessions are loaded and the models box says how to get a model; these three say nothing, so a user cannot tell loading from broken from genuinely empty.
- **Two commands answer nothing.** The queue and doctor commands leave the screen byte-identical to the idle screen — no box, no toast, no error.
- **A transient banner floats over centered content.** At all three widths the banner lands on the centered "Type a prompt to begin" line and splices it: the left fragment reads as a truncated word and the right fragment keeps the tail of the word it covered. At 80x24 it also collides with the hint row.
- **The notification surface draws into the sidebar.** The history rows interleave with the sidebar's own rows, producing lines that splice two unrelated texts mid-word, on the one surface a user opens in order to read an error carefully.
- **A box clips its error line and its footer at 150x45.** The tasks box's error line loses its ending and its footer loses its last verb, at a width where the text comfortably fits — the box is narrower than the text it holds.
- **Titles with subtitles clip to two letters at 80x24.** Several boxes show a two-letter title where the bare surface name would have fit.
- **One footer ends with a dangling separator**, and another uses a caret notation for a page key while every other surface spells the same key out.

Not covered: the live pass skipped several surfaces at some sizes, and it ran without a live session, so a surface's populated state was not observed. The milestone's empty-state work is therefore about the empty state; a populated surface's column budget is inferred from the row builder, not observed.

## 4. Invariants that must not regress

- **A surface's chrome never overlaps the content beneath it.** The banner and the notification history each own a region or do not draw.
- **A footer names only verbs that exist** and, when it does not fit, loses a whole verb rather than part of one.
- **An empty state names the empty condition** and, where a next step exists, names that too.
- **The dialog frame contract holds.** Verbs stay on the frame's bottom edge; the box's own title keeps its subtitle only when it fits.
- **A surface that answers nothing is not left silent** — every command that cannot run says why.
- **The key notation is consistent** across surfaces, and the notation choice is the shared one, not per-surface.

## 5. Scope

### In scope

- The narrow-width column budget of the list surfaces that carry a description column.
- The footer composition when the available width is smaller than the footer.
- The title row when the subtitle does not fit.
- The empty-state copy of the three silent boxes.
- The feedback of the two commands that answer nothing.
- The placement of the transient banner, and the notification surface's region.
- The key notation.

### Explicitly out of scope

- The dialog input, hint and list-geometry defects (M001).
- The width and colour helpers themselves (M004); this milestone uses them.
- The transcript's click and search arithmetic (M002).
- Any new surface, command, key or toast type.
- The desktop frontend, which has its own layout.

## 6. Required production changes

### 6.1 A description column is present or absent, never a stub

At a width where the description column cannot hold a readable amount of text, the surface drops it rather than painting two-character fragments. The alternatives — a readable minimum with the rest elided, or a stacked row — are different surfaces, and the owner picks (D2). The milestone's default is to drop the column and keep the row readable, because a fragment carries no information and costs the row its width.

### 6.2 A footer that does not fit loses a whole verb

The footer composition drops trailing verbs with their separators until the remainder fits, rather than clipping the last verb. The shared hint vocabulary owns the separator, so the rule lands in one place and every surface inherits it.

### 6.3 A title keeps its subtitle only when it fits

A title row that cannot hold the subtitle shows the bare surface name instead, so a box is identifiable by its title at any width.

### 6.4 An empty box says so

The three boxes gain the same shape of empty state the sessions and models boxes already use: what the box holds, why it is empty, and what to do about it. The wording is the owner's (D1); the shape is the milestone's.

### 6.5 A command that cannot run answers

The two commands that leave the screen unchanged produce the feedback their neighbours produce — a usage box, a toast, or an error-bearing completion — naming the precondition they are missing. If the command is blocked for a role rather than a state, the refusal says which role.

### 6.6 The banner owns a region

The transient banner draws in a region of its own — above the composer, or in the row the frame plan reserves for it — rather than over the centered content. The content it overlapped is then fully readable again, at every width.

### 6.7 The notification surface owns its region

The notification history does not draw into the sidebar's region. Either the surface takes the region it needs, or the sidebar yields it while the surface is open.

### 6.8 A box fits the text it holds

The tasks box's error line and footer are wrapped or budgeted rather than clipped. The general rule: a box's content rows are measured against the box's inner width, and a row that does not fit is wrapped or elided with a marker, never cut at the frame.

### 6.9 One notation for a key

The caret spelling is retired in favour of the spelling the rest of the crate uses. The change is in one shared place if the notation is produced by a helper, and in the surface otherwise.

### 6.10 The guard and the test

Add a render test at 80x24 over the named surfaces that fails when a footer or a title is clipped mid-word, when a box paints an empty body with no empty-state line, and when a command leaves the frame unchanged. The check lives in the render family rather than in a static guard, because the defect is a rendered result. A static guard is added only if the footer composition gains a shared helper whose contract can be checked statically; that guard carries a `--self-test` and is wired into `scripts/verify.sh`'s `run_guards()`.

## 7. Ordered work packages

1. **W1 — the footer composition.** The shared helper, if one exists, or the shared row it is drawn by. Independent and it benefits every surface.
2. **W2 — the title row.** Independent of W1.
3. **W3 — the description column budget.** The decision first, then the change.
4. **W4 — the empty states.** The copy decision first, then the change.
5. **W5 — the two commands' feedback.** Independent.
6. **W6 — the banner's region.** Independent and the most visible.
7. **W7 — the notification surface's region.** Independent of W6.
8. **W8 — the box content budget.** Independent.
9. **W9 — the key notation.** Independent and small.
10. **W10 — the render test and the receipts.**

## 8. Failure, cancellation, restart, contention semantics

No task, lock or cancellation path changes. The banner and the notification surface are transient views over cached state; moving them into a reserved region changes where they are drawn, not when they appear or disappear.

The empty states are states, not errors: a box that is loading says it is loading, and a box that has nothing says it has nothing. A box that has not yet loaded must not claim emptiness, which is the distinction the sessions and models boxes already make.

## 9. Compatibility and migration

No public type changes and no wire changes. The footer and title composition changes what a row looks like at narrow widths; the surfaces at 150x45 and wider must render byte-identically, and a difference there is a defect unless this plan says so.

## 10. Required tests

- **Unit:** the footer composition drops whole verbs and never leaves a dangling separator; a title with a subtitle that does not fit shows the bare name; the description column is absent rather than a stub at a narrow width; the empty-state line is produced for each of the three boxes.
- **Render family:** a new member that renders the named surfaces at 80x24 and asserts that no footer or title row is clipped mid-word, that no box paints an empty body, and that the banner's region does not overlap the content.
- **Existing families:** `cargo test -p codegg-tui --lib` and the `tui_render` family pass unchanged.
- **Live receipt (`tui-test`, required):** the agents roster, the three empty boxes, the two commands, a toast and the banner, at 80x24 and 150x45; the agents roster and the sessions box at 240x45. The lane recipe is at `plans/closure/legibility-and-agent-context/receipts.md` §1.
- **Anti-vacuity:** the render test must fail against the baseline. The implementing agent proves that by running the new test against the unmodified surfaces before the fix lands, and records the result.

## 11. Required verification commands

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
cargo test -p codegg-tui --test tui_render -- narrow_terminal_surfaces
python3 scripts/audit_legibility.py --check
scripts/verify.sh quick
```

## 12. Documentation updates

- `docs/tui.md`: the empty states, the narrow-width behaviour of the list surfaces and the key notation.
- `architecture/tui.md`: the frame plan section gains the rule that chrome owns its region and that a footer loses a whole verb, with the paired skill at `.opencode/skills/tui/SKILL.md` updated in the same change.
- `plans/registry.md`: the milestone moves to active when work begins.

## 13. Acceptance criteria

- At 80x24 no description column is painted as a two-character stub.
- At 80x24 no footer is clipped mid-word and no footer ends with a dangling separator.
- At 80x24 every box title is identifiable.
- The context, cost and usage boxes say what they hold and what to do when empty.
- The queue and doctor commands produce a visible answer.
- The transient banner does not overlap the text beneath it at any width.
- The notification surface does not draw into the sidebar.
- The tasks box shows its whole error line and its whole footer at 150x45.
- One key notation is used across surfaces.
- The new render test fails against the baseline and passes after the fix.

## 14. Stop conditions

Report rather than improvise when:

- The owner has not answered D1 or D2. The copy and the column policy are decisions, and a milestone that guesses them will be re-litigated.
- The banner's new region cannot be reserved without changing the frame plan's row budget, which would move the transcript's floor.
- The notification surface's region cannot be taken without changing the sidebar's contract with the panel host.
- The empty-state line would need a new toast disposition or a new dialog type; the toast manifest is orchestrator-owned and this milestone reports the need rather than editing it.
- A surface's populated state shows a column problem the empty-state capture could not reveal, and fixing it needs a decision this milestone does not own.

## 15. Closure evidence required

A closure record at `plans/closure/tui-surface-correctness-and-usability/005-status.md` with: the requirement-to-evidence matrix over §13; the owner's answers to D1 and D2; the code fixes with their symbols; the render test's before-and-after result, including the failure against the baseline; the live receipt files at each size; the invariant review; the unresolved findings; and the roadmap and registry dispositions.

## 16. Handoff notes

- This milestone is the only one in the line whose defects were observed rather than read, and its receipts are its evidence. Keep them.
- The render test must fail against the baseline before any fix lands. A test that passes before the change proves nothing.
- The banner and the notification surface are separate regions and separate work packages; do not fix one by moving the other.
- The decisions are the owner's. Prepare the three options for D1 and the two for D2 with receipts for each, and let the choice be recorded.

## Source verification

Verified 2026-12-03 against the installed release binary built from `06c339673`: the captures and their text dumps were taken at 80x24, 150x45 and 240x45 in an isolated lane under `/tmp`, and the owner's daemon socket was recorded before and after the run and was unchanged. The baseline behaviour was additionally read from the tree. No `cargo` command was run for this plan.
