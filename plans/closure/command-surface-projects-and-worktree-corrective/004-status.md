# M004 — The worktree picker and switching: implemented, awaiting owner acceptance

Status: **implemented — awaiting owner acceptance.** Branch `feat/auto-20261128-eff72923`,
on top of `M001`–`M003`. Not self-closed. ADR-0077 was accepted by the owner's
instruction to implement M001–M006 in full; it is recorded as accepted with that
attribution and with two amendments, never self-accepted.

## Requirement-to-evidence matrix

- **No deep link.** `dispatch_worktree` (which opened the dashboard and then
  `begin_selector`) is deleted. Bare `/worktree` mounts `Dialog::WorktreePicker` and the
  project surface stays closed. Asserted as an **absence**, which is the only way this
  regression is catchable: `bare_worktree_opens_its_box_and_never_the_project_surface`
  checks `ui_state.dialog`, `focus_manager.active_dialog_type()` **and**
  `dialog_state.workspace_dashboard.is_none()`.
- **The box lists, navigates and switches.** `app/state/worktree_picker.rs` holds the
  rows, the selection and the read's request identity; `commands/worktree_picker.rs`
  owns open/read/apply/keys/render; `components/dialogs/worktree_picker.rs` is a routing
  marker whose keys and messages are the App's, following `ProjectPickerDialog`'s
  precedent so the painted list and the answered list cannot diverge. `Enter` on a
  `ready` row launches through `SessionLaunch { ExistingManagedWorktree }`; `Esc` closes
  and drops the rows so reopening is a fresh read.
- **A switch is a launch, not a retarget.** `switch` reuses `TuiMsg::LaunchSession`, the
  same frontend-initiated launch the session tree uses, so the launch path's own
  admission stays the only authority. Test:
  `a_known_name_launches_onto_that_worktree` asserts the queued `SessionLaunch` carries
  `ExistingManagedWorktree { worktree_id }` and `parent_session_id: None`.
- **`/worktree <name>` switches directly; an unknown name is a typed notice.**
  `dispatch` resolves against the loaded rows (case-insensitive label or exact id) and
  otherwise records an in-box notice: `an_unknown_name_is_a_notice_and_launches_nothing`
  asserts the notice names the value **and** that nothing was queued. A name typed before
  the first answer is remembered and resolved by it
  (`a_name_typed_before_the_answer_is_resolved_by_it`), so a cold start does not refuse a
  name the daemon was about to report.
- **No affordance that does not work.** The box shows no create and no delete action:
  those are M005 and M006. A rendered verb that does nothing is the defect this line
  exists to remove.
- **A row the daemon does not call `ready` is listed and refused in words.**
  `enter_launches_a_ready_row_and_refuses_an_unready_one` asserts both halves.
- **A sessionless route is a named empty state, not a store error.** An empty list
  renders "this project has no managed worktrees yet"; a read failure renders its own
  line, and the completion popup says "no worktrees in this project" rather than
  "No results". State test `a_failed_read_is_not_an_empty_project` pins the distinction.
- **No second list.** The rows are one `ManagedWorktreeList` answer for
  `active_workspace_id()`, read once and shared by the box and the completion rows
  (`ensure_source_rows`). A late answer for a superseded request is dropped
  (`an_answer_for_a_superseded_request_is_dropped`).
- **The catalog declares the source, and the guard enforces the right rule.**
  `CommandForm.argument_source: Option<ArgumentSource>` with `WorktreeNames`;
  `/worktree`'s single bare form carries `argument_hint: "<name>"`,
  `argument_required: false`, `argument_source: Some(WorktreeNames)`; version 16 → 17.
  Tests: `the_worktree_form_declares_an_argument_source_and_still_accepts_bare` and
  `the_worktree_form_resolves_bare_and_by_name`.
- **`/worktree ` offers one row per worktree.** `completion_rows` appends the source's
  values after the form's own subcommands, and `handle_slash_enter` treats a selected
  source row as a *value*, routed through the same resolver a typed spelling goes
  through (`run_sourced_argument`), so there is no second dispatch path.
- **A declared source survives the form gaining a child.** The resolver's
  children-are-empty arm gained `|| argument_source.is_some()`, and
  `a_declared_source_keeps_its_names_reachable_beside_a_declared_child` builds a form
  with **both** a source and a `new` child and asserts a name still resolves. Without
  this, M005's first subcommand would make every worktree name `Unknown`.

## Where this differs from the plan, and why

Plan §6 said the descriptor "gains a second form: the worktree-name form, with
`argument_required: true`". Neither half is expressible:

1. A `CommandForm`'s `form` is a **literal** path — `insert_form_path` tokenises it into
   fixed segments — and a worktree name is not a known literal, so a name form cannot be
   declared. `build_tree` takes the *first* entry whose path is empty, so two bare forms
   are ambiguous rather than additive.
2. `argument_required: true` on the bare form spends the bare spelling:
   `finish_slash_resolution` prints `accepted args: <hint>` and dispatches nothing,
   so `/worktree` could never open the picker.

So there is **one** bare form that *accepts* an argument. ADR-0077 was amended at
acceptance to state the rule as "a declared source requires the form to accept an
argument (`argument_hint` non-empty)", with the reasoning recorded rather than the
deviation left implicit. The guard enforces that rule and its self-test injects a source
on a hint-less form and requires the rejection.

## What the dashboard's worktree section still holds

The project surface keeps its tree, its detail pane and its workspace-launch sheet. The
picker absorbs **listing and switching**, which is what `/worktree` was asked to own. It
does **not** absorb the dashboard's per-workspace expansion, project membership, team
section or archive/restore lifecycle, none of which is a worktree-manager verb; per D3
those stay on the project surface with this note as the recorded reason.

## Desktop parity

`WorktreeNames` is implemented by the TUI. The desktop implements nothing and is
conformant under ADR-0077 rule 3 — it renders the form's hint and the daemon stays the
authority for the value. The wire's `CommandFormDto` does not carry the field; that DTO
already projects a subset of the form (it carries neither `summary` nor the form's
`capability`), so this is the existing shape, not a new omission. This section exists so
the record does not claim desktop parity it did not build.

## Commands run

```
cargo test -p codegg-core --lib -- command_catalog command_tree   # 24 passed
cargo test -p codegg-tui --lib                                   # 3368 passed, 1 ignored
cargo test -p codegg-tui --lib -- worktree_picker                 # 14 passed
python3 scripts/check_command_catalog_ownership.py --self-test    # all cases rejected
python3 scripts/check_command_catalog_ownership.py                # clean
python3 scripts/check_frontend_action_set.py                      # clean
python3 scripts/check_test_assertion_quality.py                   # pass
python3 scripts/check_test_duplication.py                         # pass
python3 scripts/check_first_party_skills.py                       # pass
cargo fmt --all && git diff --check                              # clean
```

**§7 work package F — captured in part, blocked in part.** The evidence is
`live-receipts-2026-12-01.md` in this directory.

- **Captured:** the box listing real worktrees at 150×45, two `ready` managed checkouts,
  with the footer's verbs.
- **Captured, dispatch half only:** `Enter` on a row emits the launch, and the store shows
  three new sessions in the selected checkout (3 → 6) with `existing_managed_worktree`
  placements. The **landing** half needs a model to open a session, and this isolated data
  home has none (`No last-used model`) — the same limit
  `tui-workspace-central-surface-corrective/live-receipt-006-010.md:82` recorded.
- **Blocked:** `/worktree <name>` and the unknown-name refusal. Both are unreachable from
  the composer: the argument menu offers the literal `new` row, `Esc` clears the line, and
  `Enter` runs `new`. Measured — `/worktree definitely-not-a-worktree` created
  `codegg/worktree/83f12e98b724`. That is finding F2 in the evidence file, a defect this
  milestone does not own a fix for.
- The live receipt also found that the box lists **nothing** once the session stands on a
  worktree checkout (F1), so "switching back" from the box is unreachable in this build.

## Corrective (M005)

M004 deleted `dispatch_worktree`, which was the only production caller of the
dashboard's name selector. The selector's chain survived, so `cargo check` reported
`begin_selector` as never used — a warning `verify.sh full`'s `clippy -D warnings`
denies, which means this record's "clean" receipts covered `quick` only and this was
red at `full` all along. Removed in the M005 follow-up: `begin_selector`, `finish_selector`,
`selector_matches`, `select_workspace_target`, `resolve_pending_selector`, the
`pending_selector` / `selector_project_index` / `selector_worktree_probes` state and its
reset, both completion-applier hooks that fed them, six tests, their `cache_workspace`
helper, and an unused `Widget` import in the picker marker. Nothing replaced it: the
dashboard selects by keyboard, and `/worktree <name>` is the picker's own selector now.
