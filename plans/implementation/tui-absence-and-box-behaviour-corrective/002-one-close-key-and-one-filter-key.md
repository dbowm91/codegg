# TUI Absence and Box Behaviour Milestone B002 — One close key and one filter key

Status: implemented — closed; closure record `plans/closure/tui-absence-and-box-behaviour-corrective/002-status.md`.

Repository baseline: `1c40b84cb` (branch `feat-auto-20261128-eff72923`).

Source roadmap:

- `plans/subsystems/tui-absence-and-box-behaviour-corrective-addendum.md#7-milestones` (B002)

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md`

Applicable ADRs:

- ADR-0042 — the `space`-chord composer amendment and the four-chord model. This milestone adds no chord and changes none.

Primary class: capability

## 1. Objective

`Esc` closes every box from Normal mode in one press, `i` enters the filter from Normal on every filterable box, and the mode badge reports the mode the box is actually in. `q` may survive as a documented alias; it may never be the only way out.

## 2. Why this milestone is plannable now

The addendum requires an exhaustive inventory before any key changes, and the planning pass completed a partial one (§3). Work package A finishes it across the dialog modules the planning pass did not open. The milestone does not need the inventory to be complete to be bounded: package A is a read, and no key changes until it is committed.

## 3. Current implementation evidence

The planning pass read these handlers directly at `1c40b84cb`. Three shapes exist, which is the defect:

| Box | Close | Filter entry | `Esc` today |
|---|---|---|---|
| `components/dialogs/help.rs` (`HelpDialog::handle_key`) | `q` in Normal | `i` or `a` | Insert → Normal; Normal with a query clears it; closes only when empty |
| `components/dialogs/files.rs` | `q`; `Shift+Q` closes the dialog | `i` → `TreePanelMode::Insert` | clears the filter only, never closes |
| `components/dialogs/agents.rs` | `q`; `Shift+Q` closes the dialog | not read | `None` — a mode switch, never an exit |
| `job_detail.rs`, `task_view.rs`, `run_detail.rs`, `connection_selection.rs`, `security_review.rs`, `source_preview.rs`, `device_secret.rs`, `trigger_secret.rs` | `Esc` or `q` | not read | closes |
| `chat_browser.rs` | `Esc` or `q` | — | exits |

The badge is not one renderer. `panels/terminal.rs` paints `NOR`/`INS` from its own `typing` field, and `editor_inline_assist.rs` maps `InputMode::Normal` to `NOR`. A box's badge and its dispatch can therefore disagree, which is the second half of the owner's finding.

**Not inventoried in the planning pass:** `model.rs`, `mcp.rs`, `theme.rs`, `session.rs`, `plugin.rs`, `permission.rs`, `question.rs`, `review.rs`, `status_line.rs`, `task_schedule.rs`, `panel_manager.rs`, `panel_list.rs`, `command.rs`, `goto.rs`, `tree.rs`, `files.rs`'s panel mode, and the App-painted pickers (`worktree_picker.rs`, the project picker in `render.rs`). Work package A owns them.

The guard to consult is `scripts/check_tui_composer_key_authority.py`; it exists and is the declared key authority for this crate.

## 4. Invariants that must not regress

- `Esc` is never inert in Normal mode. A box may add a key; it may not remove `Esc`.
- No new chord and no new key outside the four-chord model in `architecture/tui.md`.
- A box that carries an authorization answer (`permission.rs`, `question.rs`) maps `Esc` to its existing explicit outcome — deny, decline or cancel — and never to a silent dismissal. The mapping is recorded in the table.
- A guard is not weakened, a test is not `#[ignore]`d, and no `#[allow]`/`#[expect]` is added. A test that pins `q` is rewritten with old and new quoted.
- The panel exit (`Shift+Q`) is untouched.

## 5. Scope

### In scope

- The dialog host's key dispatch, and the per-dialog handlers that answer `q` or swallow `Esc`.
- The filter-entry key and the badge render for every box that has a filter.
- The inventory table, committed to the closure record.

### Explicitly out of scope

- Moving a box into a panel (B003).
- The toast frame (B004) and the help pager keys (B005).
- The panel manager's geometry and the command catalog.
- The composer's own `Esc` (Insert/Normal switch) outside a box.

## 6. Required production changes

### Frontend or operator surface

- One close path: the dialog host dispatches `Esc` before any dialog-specific handler, and a dialog that wants another key adds it rather than replacing `Esc`.
- `Esc` from Normal closes in one press, discarding an active query. `Esc` from Insert leaves Insert, as the composer already does; a box with no Insert state closes directly.
- `i` enters the filter from Normal on every filterable box. `a` may remain an alias where it exists today.
- The badge is derived from the same field the filter dispatch reads, not asserted beside it.

### Documentation and static guards

- `architecture/tui.md` records the close key, the Insert/Normal rule and the badge derivation.
- `docs/tui.md` tells a user what `Esc` does and what `i` filters.
- `scripts/check_tui_composer_key_authority.py` is extended only if a binding is genuinely new; a new binding is a declared change to that guard, never an unreviewed one.

## 7. Ordered work packages

### Work package A — Complete the inventory

Intent: every box classified before a key moves.

Required changes: none. Extend the table in §3 to every module that returns a `TuiMsg::CloseDialog` or a `*Close` variant, with columns: module, symbol, close keys, filter entry, badge source, what `Esc` does in Insert and in Normal, and whether the box carries an authorization answer.

Acceptance evidence: the table in the closure record; no module that can close left unclassified.

### Work package B — One close path

Intent: `Esc` cannot be swallowed by a dialog that forgot it.

Required changes: the host dispatches `Esc` to close before the focused dialog's handler, unless the dialog declares an Insert/answer state that consumes it. The declaration is per dialog and visible in one place.

Acceptance evidence: a test per box that one `Esc` in Normal closes it; a test that `Esc` in Insert leaves Insert and does not close.

### Work package C — Retire the `q`-only exits

Intent: no box depends on `q`.

Required changes: remove `q` where it is the only exit; keep it as a documented alias where the table records a reason. Every surviving binding is an exception with a reason in the table.

Acceptance evidence: a test that `q` still closes where it survives; the table's exception rows.

### Work package D — The filter key and the badge

Intent: `i` and the badge tell the same truth.

Required changes: `i` from Normal enters the filter on every filterable box; the badge reads the field the dispatch reads. Replace the terminal panel's hand-rolled `typing` badge only if it can be derived from the same state — otherwise record why it cannot.

Acceptance evidence: a test that `i` reaches the filter and the badge reads `INS`; a render test per filterable box.

### Work package E — Rewrite the pinned tests

Intent: the old keys are not silently preserved by a test.

Required changes: rewrite every test that asserts `q`-only close or `Esc`-clears-first, quoting the old and the new expectation in the commit message.

Acceptance evidence: no test asserts the retired behaviour; the commit message carries both expectations.

## 8. Failure, cancellation, restart, and contention semantics

- Closing a box cancels its in-flight request through the existing request-state type; a completion that arrives after the close is dropped, not applied to a reopened box.
- A reopened box enters its initial mode, not the mode the closed instance held.
- Two boxes cannot own the same key dispatch; the host routes to the focused dialog only.

## 9. Compatibility and migration

No protocol, storage or configuration change. The keys are frontend-only. A user's persisted panel layout is unaffected.

## 10. Required tests

### Focused unit tests

- One `Esc` in Normal closes each box.
- `Esc` in Insert leaves Insert and does not close.
- `i` enters the filter from Normal.
- The badge matches the mode field.

### Render tests

- The pinned frame per box after the key change.

### Negative tests

- A box with a query open closes in one `Esc` press.
- `Esc` in a permission or question box produces its explicit outcome, not a silent dismissal.

### Restart and recovery tests

- A completion arriving after close does not mutate the reopened box.

## 11. Required verification commands

```bash
cargo test -q -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
python3 scripts/check_tui_composer_key_authority.py
rustfmt --edition 2021 --check <each changed file>
```

The implementer does not run `scripts/verify.sh`; the orchestrator runs `scripts/verify.sh quick` before the milestone is reported complete.

## 12. Documentation updates

- `architecture/tui.md` — the close key, the Insert/Normal rule, the badge derivation.
- `docs/tui.md` — what `Esc` and `i` do.

## 13. Acceptance criteria

1. Every box closes on one `Esc` from Normal.
2. No box's only close key is `q`.
3. `i` enters the filter on every filterable box, and the badge reports the real mode.
4. A box with a query closes in one press.
5. A permission or question box's `Esc` is its explicit outcome, never a silent dismissal.
6. The inventory table is committed and complete.
7. `quick` passes.

## 14. Stop conditions

Stop and report rather than improvise when:

- a box's `Esc` is load-bearing for an authorization answer and the explicit outcome is not obvious from its handler;
- a `q` binding sits in a text input where the letter is data;
- a guard pins the old key and cannot be rewritten without narrowing what it protects;
- the host cannot dispatch `Esc` ahead of the dialog without changing a public type outside the TUI crate.

## 15. Closure evidence required

- The complete inventory table.
- A live receipt at 150x45 and 240x45 for one box of each shape (query, Insert, authorization).
- The rewritten tests, with old and new expectations quoted in the commit message.
- `quick` result, labelled as run or not run.

## 16. Handoff notes

- The three shapes in §3 are the whole defect: some boxes close on `Esc`, some on `q`, and one treats `Esc` as a mode switch. Fixing only the boxes the owner named leaves the rest.
- Do not add a second key authority. The host is the place; per-dialog handlers add, they do not replace.
- `Esc` discarding a query is a deliberate loss. Say so in `docs/tui.md` rather than letting a user discover it.
