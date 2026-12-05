# TUI Absence and Box Behaviour Milestone B001 — Truthful absence and first paint

Status: implemented — closed; closure record `plans/closure/tui-absence-and-box-behaviour-corrective/001-status.md`.

Repository baseline: `7ea5d47b7` (branch `feat/auto-20261128-eff72923`). No code change precedes this plan; the planning documents added with it are `plans/subsystems/tui-absence-and-box-behaviour-corrective-addendum.md` and this file.

Source roadmap:

- `plans/subsystems/tui-absence-and-box-behaviour-corrective-addendum.md#7-milestones` (B001)

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md`

Applicable ADRs:

- None. The four-chord model in `architecture/tui.md` is unchanged; this milestone adds no key.

Primary class: capability

## 1. Objective

A hosted panel never renders "has nothing to show yet", and opening the terminal paints a shell instead of an instruction to press a key. Each surface states one of three things — loading, empty within a named scope, or failed with a reason.

## 2. Why this milestone is ready

No hard dependency. The strings are local to two modules, the vocabulary is presentation-only, and the sibling line (`sessionless-workspace-authority-corrective`) owns the data behind the panels but does not gate the wording. The milestone can land before or after that line's C001 without conflicting: it changes what a panel *says*, not what it *loads*.

## 3. Current implementation evidence

- `crates/codegg-tui/src/panels/hosted.rs` carries the "has nothing to show yet" sentence as a panel fill state.
- `crates/codegg-tui/src/panels/terminal.rs` carries the "press i for a shell" hint.
- `docs/toast-disposition.toml` records two occurrences of "has nothing to show yet". It is a banked manifest: entries are removed with the code change that removes the string, and a ceiling is never raised.
- The owner's frames show the sentence on Plugins (`installed · trust`), Models (`switch · provider`) and Files (`browse · open in editor`), and the terminal hint on a freshly opened Terminal panel.
- `commands/panels.rs` already expresses a `PanelFill::Cannot("no active session")` variant for some panels, so a truthful failure state exists in the type; the placeholder is what several panels use instead.

## 4. Invariants that must not regress

- A surface never states an absence it did not establish.
- No guard is weakened, no test is `#[ignore]`d, and no `#[allow]`/`#[expect]` is added. A test that pins the placeholder is **rewritten**, and the commit message quotes the old and the new expectation.
- `docs/toast-disposition.toml` may only shrink.
- The panel host's loading semantics are unchanged: a panel that is loading still says so and still becomes a real panel when its data arrives.

## 5. Scope

### In scope

- The placeholder vocabulary of every hosted panel.
- The terminal panel's first paint.
- The session side panel's live sections (jobs, subagents, todos) in their idle state, so a reader can tell they exist before a snapshot arrives.
- The tests that pin those strings, and the disposition manifest entries they own.
- `docs/tui.md` where it describes what an unloaded panel shows.

### Explicitly out of scope

- Why a panel has no data (sibling line).
- The `not a git repo` substitution and the `+N/-M` stat (sibling line C002/C004).
- Any key binding, including `Esc`, `i` and `q` (B002).
- Toast geometry (B004).
- The panel manager's layout and geometry.

## 6. Required production changes

### Frontend or operator surface

Introduce a presentation type for a panel's body that cannot be constructed without saying which of the three states it is, and make the hosted-panel fill produce it. The placeholder becomes unrepresentable rather than merely unused: a future panel cannot reach for it.

The terminal panel paints its shell region on first open. Where the shell cannot be created yet, it paints the reason it cannot — not an instruction to enter a mode.

### Documentation and static guards

- `docs/tui.md`: what an unloaded panel shows.
- `docs/toast-disposition.toml`: remove exactly the entries whose strings no longer exist.
- If a guard scans for placeholder text, extend it to reject the retired sentence; do not add a guard that merely lists the current strings.

## 7. Ordered work packages

### Work package A — Inventory

Intent: find every site that produces the placeholder and every test that pins it.

Required changes: none. Produce a table of module → symbol → rendered sentence → the state it is standing in for. Use `tools.grep` for the literal; read `hosted.rs` and every panel module that builds a fill.

Acceptance evidence: the table in the closure record; no site left unclassified.

### Work package B — The three-state body

Intent: make the placeholder unrepresentable.

Required changes: a body type with loading / empty-with-scope / failed-with-reason; the hosted fill and each panel construct one.

Acceptance evidence: a compile-time guarantee (no variant exists for "nothing to show yet"), plus a render test per panel asserting the sentence it now paints.

### Work package C — Terminal first paint

Intent: opening the terminal shows a terminal.

Required changes: `panels/terminal.rs` paints the shell region on first open; the hint string is deleted, not reworded.

Acceptance evidence: a live receipt at 150x45 showing a shell prompt in a freshly opened Terminal panel; a render test that the retired hint does not appear.

### Work package D — Manifest and docs

Intent: leave the manifests truthful.

Required changes: shrink `docs/toast-disposition.toml` by the removed entries; update `docs/tui.md`.

Acceptance evidence: the guard that reads the manifest passes; the entry count falls by exactly the removed strings.

### Work package E — The session panel's live sections when idle

Intent: a reader can tell that the session panel carries live work even when nothing is running.

Required changes: the Subagents, Jobs and Todos sections render in a no-snapshot state with one line naming their state, instead of being indistinguishable from absent content. Do not invent rows, and do not print a count that was never observed.

Acceptance evidence: a render test that the three section headers and their idle lines appear with no snapshot; a live receipt from a lane with no session showing them.

## 8. Failure, cancellation, restart, and contention semantics

- A panel whose load fails mid-flight shows `failed(reason)`, not empty. An empty state is a claim about the world and may only follow a completed load.
- A panel reopened after a failure re-enters loading rather than showing the stale reason.
- Concurrent panels loading the same data each own their state; no panel's fill is written by another's completion.

## 9. Compatibility and migration

No protocol, storage or configuration change. The strings are frontend-only. A user's persisted panel layout still resolves; only the body text differs.

## 10. Required tests

### Focused unit tests

- The three states render their sentences.
- The terminal panel's first paint contains a shell region.

### Integration tests

- A hosted panel loaded with no data shows empty-with-scope, not a placeholder.
- A panel whose load returns an error shows the reason.

### Restart and recovery tests

- Reopening a failed panel re-enters loading.

### Security and negative tests

- The retired strings are absent from the rendered frame. Assert the absence explicitly; do not rely on the new string being present.

### Migration and compatibility tests

- `docs/toast-disposition.toml` parses under its guard after the shrink.

## 11. Required verification commands

```bash
cargo test -q -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
python3 scripts/check_toast_disposition.py
rustfmt --edition 2021 --check <each changed file>
```

The implementer does not run `scripts/verify.sh`; the orchestrator runs `scripts/verify.sh quick` before the milestone is reported complete.

## 12. Documentation updates

- `docs/tui.md` — what an unloaded panel shows.
- `architecture/tui.md` — only if the panel-body contract is architectural; if it is, name the type.
- `docs/toast-disposition.toml` — shrink.

## 13. Acceptance criteria

1. No hosted panel renders "has nothing to show yet".
2. Every panel's body names its state.
3. A freshly opened Terminal panel shows a shell prompt, and "press i for a shell" does not appear anywhere.
4. The tests that pinned the old strings are rewritten, with old and new quoted.
5. `docs/toast-disposition.toml` is smaller by exactly the removed entries.
6. `quick` passes.
7. With no session and no snapshot, the session panel still shows that Subagents, Jobs and Todos exist, and says they are empty rather than omitting them.

## 14. Stop conditions

Stop and report rather than improvise when:

- a panel's "empty" state cannot be distinguished from a failed load without new data (that is the sibling line's work);
- making the placeholder unrepresentable requires changing a public type outside the TUI crate;
- a test that pins the placeholder also encodes a second behaviour that would be lost;
- the terminal cannot paint a shell without a session, and the fix therefore depends on the sibling line's C003.

## 15. Closure evidence required

- The inventory table.
- A live receipt at 150x45 and 240x45 for Files, Models, Plugins and Terminal.
- The rewritten tests, with old and new expectations quoted in the commit message.
- The manifest's before/after entry count.
- `quick` result, labelled as run or not run.

## 16. Handoff notes

- The placeholder may be produced in more than one module; work package A exists because a partial replacement leaves the sentence alive in the paths the owner screenshotted.
- `docs/toast-disposition.toml` is orchestrator-owned in this repository's convention; if the implementer is not the orchestrator, leave the shrink to the orchestrator and say so, rather than editing it.
- The terminal's first paint may be blocked on a session by design. If so, this milestone delivers the deletion of the hint and the truthful reason, and C003 delivers the shell.
