# TUI Surface Correctness and Usability Milestone M007 — Editor history and modal-line key fidelity

Status: ready for handoff
Repository baseline: `06c339673`

Source roadmap: `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` §7 (M007)

Long-term requirements:

- `plans/000-long-term-specification.md` §4.4 — a frontend owns its input model, and the key it claims must be the key it accepts.
- `plans/000-long-term-specification.md` §4.7 — correctness before transparent magic: a cursor that lands where the reader was, not where the edit started.

Applicable ADRs: none.

Primary class: invariant + polish

## 1. Objective

Two defects in the editor's own surface. First, a redo lands the cursor at the position the edit started from rather than the position the edit left, and resurrects a selection set the edit had already cleared. Second, the colon command line and the command palette reject a printable key that arrives with the shift modifier, while the search line and the insert table accept it — so an uppercase letter typed into a path or a name vanishes instead of appearing.

## 2. Why this milestone is ready

No hard dependency.

**Must not be in flight with M004.** M004 changes the editor's search path, which lives in the same module and in the same command file this milestone edits. The two are disjoint in behaviour and should be sequenced, not merged.

Interface dependencies are stable: the editor's undo tree, its history cursor and its guards are unchanged in shape by this milestone; the fix is what a history node remembers and which spelling of a key the two modal lines accept.

## 3. Current implementation evidence

- **Redo restores the pre-edit position.** Read at baseline `06c339673`. The history traversal restores, for both walk directions, the recorded position and selection set of the last applied edge, and the value it restores is the node's pre-edit cursor and pre-edit selection set. The node itself records only the pre-edit position and the pre-edit selections; the post-edit position exists on the edit, not on the node. The result is that undo puts the reader back where they were — correct — and redo puts them back where they were *before the edit*, which is not where the text now ends. The selection set behaves the same way: the edit funnel clears every selection on an accepted edit, and redo restores the selections that existed before it.
  The traversal's own contract is otherwise sound and must not change: the cursor moves only after the text does, a refused first edge leaves everything where it was, and the history node's creation order and eviction rules are unaffected.
- **The colon line and the palette drop a shifted printable.** *Recorded by the audit's source reading and not re-read by the reviewer; the implementing agent reproduces it before changing it and records the reproduction as part of the closure.* The colon command line and the command palette gate their printable-character arms on an unmodified key and consume everything else, while the search line and the insert table accept the unmodified and the shifted spellings of the same key. The crate's own key-lookup documentation records that both encodings exist in the wild, and it is the reason the other two tables accept both.

Not covered: the audit read the editor's dispatch, history and prefix machinery at the baseline; it did not read every one of the editor's key tables, and it did not exercise the terminal panel's use of the shared selection machine.

## 4. Invariants that must not regress

- **Undo keeps its meaning.** An undo restores where the reader was; only redo's target changes.
- **The cursor moves only after the text does.** A refused apply leaves the document, the history and the cursor exactly where they were.
- **The history tree's shape is untouched.** No node is added or removed; the eviction bounds, the re-parenting rule and the creation-order walk stay as they are.
- **An accepted edit still clears the selections.** Redo must not reintroduce a selection the edit removed; it restores the position the edit left.
- **The editor's key guards stay green.** `scripts/check_tui_editor_key_authority.py`, `check_tui_editor_prefix_state.py`, `check_tui_editor_leaf_authority.py`, `check_tui_editor_completion_authority.py` and `check_tui_editor_apply_path.py` must not change their verdicts, and `check_tui_editor_doc_drift.py` must still see every claimed chord documented.
- **The palette still matches the command name only**, never the argument.

## 5. Scope

### In scope

- What a history node remembers about the position and the selection set, and which of the two a redo restores.
- The printable-character arms of the colon command line and of the command palette.

### Explicitly out of scope

- The editor's search cost and its per-keystroke rescan (M004).
- The editor's other key tables, its prefix grammar, its leaf tables and its completion popup.
- The composer's vertical motion and its byte reader (M004).
- The terminal panel's selection machine, which shares code with the editor's.

## 6. Required production changes

### 6.1 The history node remembers where the edit left the reader

The post-edit position — and the post-edit selection state, which after an accepted edit is empty — are recorded on the history node alongside the pre-edit ones. Undo restores the pre-edit values, redo restores the post-edit ones, and the traversal picks the side from the walk direction rather than from the node's single field.

The shape is the owner's choice between storing both positions on the node and storing a direction-aware pair. Either way, one fact — where the reader was — is stored once and read by both directions, rather than the traversal inferring a position from a field that means the other direction.

### 6.2 The two modal lines accept the spelling the others accept

The colon line's and the palette's printable-character arms accept the unmodified and the shifted spellings of a printable key, exactly as the search line and the insert table do. Nothing else about those two handlers changes: the palette still completes the command name only, the colon line still owns every key while it is open, and the catch-all still consumes a key the box has no use for.

If the reproduction shows that the two tables differ for a reason other than the modifier check — a different escape convention, a different terminal profile — then this item stops and reports, because changing the convention would be a wider change than this milestone.

## 7. Ordered work packages

1. **W1 — the redo position.** The smallest item, with the clearest test. Independent of W2.
2. **W2 — the two modal-line arms.** Independent of W1.
3. **W3 — the guard and the receipts.** The guard is written once both fixes exist so it can pin the fixed shapes.

## 8. Failure, cancellation, restart, contention semantics

No task, lock, cancellation or restart path changes. The history is a session-local structure and is not persisted, so a change to what a node remembers affects only the current session.

Redo after a refusal is unchanged: a refused apply moves neither the text nor the cursor, and a redo that has nothing to redo still reports the boundary in the same way.

## 9. Compatibility and migration

No public type changes and no wire changes. The history node is internal to the editor's presentation state; adding a field to it changes no saved state, no config key and no protocol.

## 10. Required tests

- **Unit:** an edit that moves the cursor forward, undone and redone, leaves the cursor at the edit's end and not at its start; an edit made with a selection set leaves no selection after the redo; undo still restores the pre-edit position and the pre-edit selections; the traversal still refuses to move when the first edge is refused.
- **Existing families:** `cargo test -p codegg-tui --lib` and the `tui_render` family pass unchanged.
- **Guard:** the editor's own guards pass unchanged; a new check that a history node carries both positions is added only if it can be expressed as a source check that does not restate the traversal.
- **Live receipt (`tui-test`, required):** the editor route with a small file — type, undo, redo, showing the caret where the text ends; and the colon line with an uppercase letter in a path, showing the letter in the line. At 150x45.
- **Anti-vacuity:** the reproduction of the modal-line defect is recorded before the fix lands, including the spelling that failed.

## 11. Required verification commands

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
python3 scripts/check_tui_editor_key_authority.py --self-test
python3 scripts/check_tui_editor_doc_drift.py
python3 scripts/audit_legibility.py --check
scripts/verify.sh quick
```

## 12. Documentation updates

- `docs/tui.md`: the redo behaviour, if it is user-visible enough to state, and the colon line's accepted keys.
- `architecture/tui.md`: the editor's history section gains the rule that a node remembers where the edit left the reader, with the paired skill at `.opencode/skills/tui/SKILL.md` updated in the same change.
- `plans/registry.md`: the milestone moves to active when work begins.

## 13. Acceptance criteria

- A redo leaves the caret at the end of the text the edit produced.
- A redo does not resurrect a selection the edit cleared.
- An undo still restores the position and the selections the reader had.
- An uppercase letter typed into the colon line and into the palette appears in the line.
- The editor's key, prefix, leaf, completion, apply-path and doc-drift guards are unchanged and green.

## 14. Stop conditions

Report rather than improvise when:

- The reproduction of the modal-line defect shows a cause other than the modifier check — a different escape convention, or a terminal profile the other tables do not serve.
- Recording the post-edit position would change the time-walk semantics of the creation-order traversal, which lands on a node rather than on an edge.
- The history node is shared with another surface, so the added field would change that surface's behaviour.
- The editor's doc-drift guard fails because a documented chord changes meaning; the documentation moves with the code or the change does not land.

## 15. Closure evidence required

A closure record at `plans/closure/tui-surface-correctness-and-usability/007-status.md` with: the requirement-to-evidence matrix over §13; the code fixes with their symbols; the reproduction result for the modal-line item, including the spelling that failed; the guard outputs; the live receipt files; the invariant review; the unresolved findings; and the roadmap and registry dispositions.

## 16. Handoff notes

- Sequence this after M004, not beside it: both edit the editor's command module.
- The redo defect is the one that a user feels immediately, and it is the one with the smallest change.
- Do not "fix" the modal-line item by making the search and insert tables stricter. The other two tables are the model.

## Source verification

Verified 2026-12-03 against `06c339673`: the history restore block and the history node's recorded fields in `crates/codegg-tui/src/commands/editor.rs` and `crates/codegg-tui/src/editor.rs` were read directly. The modal-line defect was recorded by the audit's source reading and is marked as not re-read here. No `cargo` command was run for this plan.
