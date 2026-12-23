# Command Surface and Dialog Management M002 — Closure Status

Status: closed

Source implementation plan: `plans/implementation/command-surface-and-dialog-management-corrective/002-one-dialog-frame.md`
Source subsystem roadmap: `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` §7 M002
Repository baseline reviewed: `0dd6274e0` (2026-12-01)

## 1. Executive finding

Every dialog in the tree now takes its edge, its title **and its verbs** from
`Section`, and a guard is what keeps them there.

The frame was already unified: every modal built its outer frame and title
through `Section`, and every dockable one selected `SectionFrame::Hosted` from
`render_in_panel`. What was not unified was the **verbs**. Every modal
appended them as a *body line* — a row of text inside the box, under the
content — while the frame already had a bottom edge. A footer drawn as a rule
plus a row of text kept a shape the frame did not own, so the verbs sat one
row above the border and a dialog's body height was a function of how many
verbs it had. `Section::hint` puts them **on** the bottom border: padded,
never marked, naming verbs while the marker names the focused surface.

The guard is the durable half. `scripts/check_dialog_frame_conformance.py`
reads the tree rather than a list, so a new modal that forgets the hint is a
finding rather than a review question. It reports **45 modules** with **one
recorded exception**, and the exception lives in a manifest
(`docs/dialog-frame-exceptions.toml`) rather than in a suppression inside the
guard. The manifest may only shrink, and a **stale** entry fails the guard as
loudly as an unmigrated dialog — a file that stopped hand-rolling a frame, a
renamed symbol, a symbol that gained or lost a frame. `--self-test` injects
each violation into a temporary copy of the tree and proves the guard rejects
it, so a green run is not vacuous.

**The one exception is unchanged.** `permission.rs` keeps its hand-built
frame, because its title row carries a second, right-aligned badge — the
request's tool icon and risk class, painted in the risk's own colour — and
`Section` owns one title, styled from the focus policy alone. The missing
primitive (a title adjunct) is registered under Deferred unregistered product
work rather than solved by weakening the frame.

**Not claimed.** No dialog **width** moved. D7 is still open, so the `/models`
box keeps the 60% of the frame it has always had. The `/worktree` picker's
verbs did move — down one row, onto the border its own frame already owned.

## 2. Requirement-to-evidence matrix

| Criterion | Evidence | Result |
|---|---|---|
| Every modal builds its edge, title and hint through `Section` | `python3 scripts/check_dialog_frame_conformance.py` — "dialog-frame ok: 45 modules, 1 recorded exception(s), no deviation", exit 0 | met |
| The exception is recorded in a manifest that may only shrink, and a stale entry fails | `docs/dialog-frame-exceptions.toml` (one entry: `permission.rs`, symbol `render`, count 3) and the guard's staleness checks | met |
| The guard is not vacuous | `python3 scripts/check_dialog_frame_conformance.py --self-test` — exit 0 | met |
| The `/worktree` picker moved onto `Section` with its verbs on the edge | `crates/codegg-tui/src/commands/worktree_picker.rs:509` (`Section::new("Worktrees", &theme).hint(&hint)`) | met |
| The hint sits on the bottom border rather than in the body | `the_hint_sits_on_the_bottom_edge_rather_than_in_the_body` (`crates/codegg-tui/src/components/dialogs/theme.rs`) and the same assertion across the dialog families | met |
| A docked dialog paints no outer border of its own | `crates/codegg-tui/tests/tui_render/invariants/docked.rs` — 41 invariant tests pass | met |

## 3. Production implementation evidence

- **The verbs moved from the body to the edge.** Each dialog's verb list is
  now handed to `Section::hint`, which paints it on the bottom border through
  the same `chrome_title` padding the title uses, and marks it never.
- **The hint is one vocabulary.** `components/hint_line.rs` owns the separator
  and the budget fit, so a dialog that runs out of width truncates its verbs
  the same way every other surface does.
- **The guard counts frames, not files.** The manifest records the **symbol**
  and how many frames that symbol builds, so a second hand-built frame in the
  same file is a finding rather than a silent pass.

## 4. Verification run

- `python3 scripts/check_dialog_frame_conformance.py` — exit 0, 45 modules, 1
  recorded exception, no deviation.
- `python3 scripts/check_dialog_frame_conformance.py --self-test` — exit 0.
- `cargo test -q -p codegg-tui --lib` — 3471 passed, 0 failed, 1 ignored.
- `cargo test -q -p codegg-tui --test tui_render -- invariants::` — 41 passed.
- `scripts/verify.sh full` — exit 100. The guard phase, the clippy gate and the
  trusted sandbox-helper build passed. The whole-workspace nextest sweep under the
  `ci` profile ran `18294 tests: 18294 passed, 0 failed, 12 skipped`. The bounded feature pass ran `5503 tests: 5497 passed, 6 failed, 5 skipped` when it was
  re-run to completion, and every one of its `6` failures is the pre-existing
  `lsp_completion_trajectory` red that the baseline `0dd6274e0` reproduces exactly
  (the findings below carry the evidence). The exit code is stated as it is rather than
  rounded to a claim this line did not earn.
- `scripts/verify.sh quick` — exit 0 (the guard is wired into it).

## 5. Residuals

- `permission.rs` remains the one hand-built frame. The guard reports it; the
  manifest records why; the missing primitive is a separate product item.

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
