# TUI Surface Correctness and Usability Milestone M001 — Dead keys and unusable boxes

Status: ready for handoff
Repository baseline: `06c339673`

Source roadmap: `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` §7 (M001)

Long-term requirements:

- `plans/000-long-term-specification.md` §4.4 — a frontend owns its own input model, so the key a surface claims and the effect that key performs are one frontend-local contract.
- `plans/000-long-term-specification.md` §4.7 — correctness before transparent magic.
- `plans/000-long-term-specification.md` §27 — an approval is a decision the user makes, not one a chord commits by accident.

Applicable ADRs: none. No ownership, protocol, storage or catalog change; every item is inside an existing key handler or an existing dialog.

Primary class: invariant + capability

## 1. Objective

Every box a user can open is usable, and every key a surface advertises performs the effect it advertises. A read-only audit recorded seven cases where that is not true today: a box whose input row accepts nothing, a diff view whose scroll keys move a field nothing reads, a tree that renders every row flat, a footer that advertises verbs the box ignores in the mode it is in, a cursor that moves nothing, approval letters that ignore the modifier key, and a chord that opens a fabricated diff.

## 2. Why this milestone is ready

No hard dependency. Each item is a correction inside one dialog module or one key arm, and no item needs a daemon, protocol or storage change.

Interface dependencies are stable: the dialog frame contract (`components::section::Section`) and the hint vocabulary (`components::hint_line::HintLine`) are already used by every modal, and the modifier discipline the editor and composer already enforce is the model this milestone copies.

## 3. Current implementation evidence

Read at baseline `06c339673`.

- **The goto box cannot be typed into.** `components::dialogs::goto::GotoDialog::handle_key` matches only `KeyCode::Esc` and `KeyCode::Enter`. The box's input buffer, its parser and its two mutation methods exist and are correct — `GotoDialog::append_char`, `GotoDialog::backspace`, `GotoDialog::parse_input` — but no key path reaches them. `GotoDialog::handle_paste` does reach the buffer, so a pasted number works and a typed one does not. The box renders an input row, so it looks usable. It is mounted at `App::push_dialog` for `Dialog::Goto`.
- **The review diff view cannot scroll.** In `components::dialogs::review::ReviewDialog::handle_key`, the `ReviewMode::DiffView` arms for `Up|k` and `Down|j` both perform `diff_scroll.saturating_add(1)`; the first should subtract. The render path enumerates the diff rows and stops at the viewport, with a comment stating that `diff_scroll` is deliberately not consulted because nothing read it. The box's own hint omits `j/k` for that reason, so the surface is honest about a scroll that does not work.
- **The session tree renders flat.** `components::dialogs::tree::TreeDialogState::flatten_nodes_to_flat` pushes `indent = 0` for every row, so the render path's indent prefix and connector never appear and a nested session is indistinguishable from a top-level one. A depth-threading implementation, `flatten_nodes`, sits beside it carrying `#[allow(dead_code)]`.
- **The status line's footer is not mode-aware.** `components::dialogs::status_line::hint_set` is a static function with no mode parameter and advertises `space`, `J/K`, `enter`, `esc` and `i`. The handler returns early when the filter is in Insert mode, so in that mode `space` and the reorder pair edit the query instead of acting. The modal already shows a mode badge, so the mismatch is visible.
- **The share box's cursor is write-only.** `components::dialogs::share::ShareDialog::cursor` is written by the `Up|k` and `Down|j` arms and read by no render path.
- **Approval letters ignore modifiers.** `components::dialogs::permission::PermissionDialog::option_for_key` maps `y/Y`, `p/P` and `n/N` to option indices, and the catch-all arm in `PermissionDialog::handle_key` applies it to any key with that code, with no modifier check. The digit arm in the same function requires `KeyModifiers::NONE` and says so in its comment. A modified letter therefore commits an approval.
- **One chord fabricates its content.** The `InputAction::OpenDiff` arm in `App::on_key` builds a diff from two literal strings and titles it `Example Diff`, and the action's help text advertises the chord. The composer claims table already notes that the verb itself is pending.

Not covered by this milestone: the editor's own key tables (owned by the editor roadmaps), the composer's claim table, and the panel host's gesture family. The audit did not reach every dialog's key-and-hint pairing; this milestone's guard is what closes that gap mechanically.

## 4. Invariants that must not regress

- **No key is added.** Each fix routes an existing advertised key to its existing effect, or removes an effect that nothing rendered. The set of keys a surface answers does not grow.
- **The approval path stays the one path.** An answer still goes through the dialog's single commit routine, so the daemon's waiter is never left parked.
- **The modal host keeps sole key authority.** No fix may make a key reach a lower modal or the prompt.
- **The dialog frame contract holds.** Verbs stay on the frame's bottom edge through `Section::hint`; a modal that grows a footer row is a contract change, not a fix.
- **The editor guards stay green.** `scripts/check_tui_editor_key_authority.py`, `check_tui_editor_prefix_state.py` and `check_tui_editor_leaf_authority.py` must not change their verdicts.
- **No new `#[allow]` is added.** The share box's dead arms are deleted rather than silenced.

## 5. Scope

### In scope

- The goto box's input path, and the truthfulness of its input row.
- The review dialog's diff-mode scroll: the render path reads the scroll offset, and the two arms move in opposite directions.
- The tree flattener's depth, and the removal of the depth-threading duplicate.
- The status line's footer as a function of its mode.
- The share box's cursor: removed, or wired to something the user can see.
- The approval dialog's modifier discipline.
- The `OpenDiff` chord: retired with its hint, or given a real source.

### Explicitly out of scope

- The transcript's click and search arithmetic (M002).
- The command handlers' async discipline and the containment defect (M003).
- Width, contrast and geometry (M004).
- Narrow-terminal column budgets, empty states and footers (M005).
- Any new dialog, command, panel or key.
- The editor's, composer's and panel host's key tables.

## 6. Required production changes

### 6.1 The goto box takes input

Route the printable and backspace keys in `GotoDialog::handle_key` to the buffer the render path already shows, using the shape the model filter uses so the two agree. The box's existing parser, error text and validity check are the contract; the fix is the key path, not the parser.

If the intent was ever a paste-only box, that is a product decision and this milestone's stop condition applies: report rather than invent an input path.

### 6.2 The review diff view scrolls

Make the render path consult the scroll offset with a clamp to the enumerated rows, and make the two arms move in opposite directions. The diff view's hint may then name the scroll keys it actually implements; the hint is derived from the same table, so it changes with the arm rather than beside it.

### 6.3 The tree keeps its depth

Thread the depth through the live flattener so the render path's indent prefix and connector are driven by the same value the flattener computed, and delete the depth-threading duplicate and its annotation. If the depth-threading implementation is the better shape, it becomes the live one and the current one is deleted — either way exactly one flattener survives.

### 6.4 The status line's footer follows its mode

Derive the footer from the mode the box is in, following the pattern the panel manager already uses for its footer. In Insert mode the footer names the filter's keys; in Normal mode it names the toggles. The mode badge stays where it is.

### 6.5 The share box's cursor moves something

Either the cursor becomes a visible focus — the copy action the box already offers — or the arms are removed. A key that consumes a keystroke and changes nothing is the defect this milestone exists to remove, so deleting the arms is a valid outcome and the hint must not name them afterwards.

### 6.6 The approval letters require the modifier they claim

Guard the letter arm and the `j/k` arms on the exact modifier set the digit arm already uses, so `Ctrl+Y` cannot grant an approval and `Ctrl+N` cannot deny one. The shifted spelling (`Y`, `P`, `N`) stays available, which means the guard admits the no-modifier and shift bitmasks and rejects the rest.

### 6.7 The fabricated diff chord

Two outcomes, and the owner picks:

- **Retire.** Remove the binding and its help text, so no key opens a fabricated diff.
- **Give it a source.** Route the action at a real diff — the change review, or the editor's pending preview — which is a larger change than this milestone and belongs to the surface that owns diffs.

The milestone's default is retirement, because the fabricated content is worse than a missing key. If the owner chooses the second outcome, this item moves out of the milestone and the milestone's closure records it.

### 6.8 The guard

Add a guard that fails when a dialog declares an input buffer it never routes to, and when a modal's letter arm commits a decision without an explicit modifier check. The first check is a static scan for dialog input methods with no call site in their own module; the second is a targeted check of the approval dialog's arms. The guard carries a `--self-test` that injects each violation class and proves rejection, and it is wired into `scripts/verify.sh`'s `run_guards()`.

## 7. Ordered work packages

1. **W1 — the approval modifier.** The security-relevant item, and the smallest. Independent of everything else.
2. **W2 — the goto box.** Independent; the box is small and the test is obvious.
3. **W3 — the tree depth.** Independent; delete the duplicate in the same change.
4. **W4 — the review diff scroll.** Independent; touches the render path and the hint together.
5. **W5 — the status line footer.** Independent; the mode-aware footer is a small function change.
6. **W6 — the share cursor.** Independent; the smallest of the six.
7. **W7 — the `OpenDiff` decision.** Last, because it may depend on the owner's answer.
8. **W8 — the guard and the receipts.** The guard is written once the six fixes exist, so it can pin the fixed shapes rather than guess them.

## 8. Failure, cancellation, restart, contention semantics

No task, lock, cancellation or restart path changes. The approval fix is inside the dialog's key handler, which runs on the UI thread and commits through the existing single commit routine; a cancelled dialog is unaffected.

The goto and status-line fixes change which keys a modal consumes. A key that previously reached the composer because a box swallowed it now reaches the box, which is the intended change, but the milestone's render tests must show the composer still receives keys when no box is mounted.

## 9. Compatibility and migration

No public type changes. The review dialog gains a field read, the tree loses one function, the status line's hint becomes a function of the mode, and the approval arm gains a modifier predicate. No saved state, config key, catalog entry or wire type is affected.

Removing the `OpenDiff` binding removes a key the user can press. That is a user-visible change and is recorded in the closure as a decided loss, not as a silent deletion.

## 10. Required tests

- **Unit:** the goto box's handler reaches the buffer for a digit, a backspace and an invalid entry, and `Enter` emits the message only for a valid index; the review diff's arms move the offset in opposite directions and the render path shows the row the offset names; the tree's flattener produces a depth that increases under an expanded node; the status line's footer differs by mode; the share box's keys either move a visible focus or are absent; the approval handler does not commit on a modified letter and does commit on the plain and shifted spellings.
- **Existing families:** `cargo test -p codegg-tui --lib` and the `tui_render` family must pass unchanged. A snapshot that changes is the defect unless this plan said so.
- **Live receipt (`tui-test`, required):** the goto box typed into; the review dialog's diff view scrolled both ways; the tree with a nested session expanded; the status line in both modes; the approval dialog with a modified letter pressed, showing that nothing was committed. At 80x24 and 150x45. The lane recipe is at `plans/closure/legibility-and-agent-context/receipts.md` §1; the lane never contacts the owner's daemon.
- **Anti-vacuity:** the guard's `--self-test` injects an unreachable dialog input method and an unguarded approval letter arm and must fail on both.

## 11. Required verification commands

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
python3 scripts/check_tui_dialog_input_reachability.py --self-test
python3 scripts/audit_legibility.py --check
scripts/verify.sh quick
```

The focused family member form is used for one behaviour: `cargo test -p codegg-tui --test tui_render -- <member>`.

## 12. Documentation updates

- `docs/tui.md`: the goto box's input, the review dialog's diff scroll keys, the tree's depth rendering, the status line's two footers, and the removal of the `OpenDiff` chord if it is retired.
- `architecture/tui.md`: a new invariant in the dialog section — a box that shows an input row accepts typed input, and a decision-committing modal's arms require the modifier they claim — with the paired skill at `.opencode/skills/tui/SKILL.md` updated in the same change.
- `plans/registry.md`: the milestone moves from ready to active when work begins, and to closing when it lands.

## 13. Acceptance criteria

- Typing a number into the goto box selects that message; an invalid entry says so; the box was previously unusable by keyboard.
- The review diff view scrolls down with `j` and up with `k`, and the window shows the rows the offset names.
- An expanded tree node renders its children indented and connected.
- The status line's footer names the keys that act in the mode it is in.
- The share box's cursor either moves a visible focus or its keys are gone and unhinted.
- A modified letter does not commit an approval; the plain and shifted spellings still do.
- No key opens a fabricated diff.
- The new guard is wired, self-testing, and fails on an injected violation.

## 14. Stop conditions

Report rather than improvise when:

- The goto box's intended contract is paste-only, or the intended input is a message number with a different syntax than the parser implements.
- Scrolling the review diff requires choosing a ring or clamp policy that the surface does not already declare.
- The tree's depth needs a value the node type does not carry.
- Fixing the approval letters would change what the digit arms accept, or would need a new dialog state.
- The owner chooses a real source for the `OpenDiff` action; that work moves out of this milestone and is registered as its own milestone.

## 15. Closure evidence required

A closure record at `plans/closure/tui-surface-correctness-and-usability/001-status.md` with: the requirement-to-evidence matrix over §13; the six code fixes with their symbols; the guard's own output and self-test output; the live receipt files and the terminal sizes they were taken at; the invariant review; the unresolved findings with severities; and the roadmap and registry dispositions.

## 16. Handoff notes

- The audit that produced these items ran at baseline `06c339673` and was read-only. Re-verify each symbol before editing; the dialog modules have moved.
- The approval modifier fix is the one item that changes what a chord means, and it is the one to land first.
- The tree and share fixes both delete code that a guard would otherwise keep alive, which is why M006 waits for this milestone.
- Do not run `cargo fmt --all` while another agent is in flight against the same crate.

## Source verification

Verified 2026-12-03 against `06c339673`: `components/dialogs/goto.rs`, `components/dialogs/review.rs`, `components/dialogs/tree.rs`, `components/dialogs/status_line.rs`, `components/dialogs/share.rs`, `components/dialogs/permission.rs`, `app/mod.rs`'s `InputAction::OpenDiff` arm and `input.rs`'s action help text were read directly. No `cargo` command was run for this plan; every verdict is source-reasoned.
