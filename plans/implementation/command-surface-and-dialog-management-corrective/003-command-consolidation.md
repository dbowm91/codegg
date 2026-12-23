# Command Surface and Dialog Management M003 — command consolidation

Status: closed. D1–D4 and D6 were answered by the owner on 2026-12-01 and this plan carries those answers; D7 concerns `/models` and is not this milestone's.
Repository baseline: `0dd6274e0` (2026-12-01)

Source roadmap: `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` §7 M003

Long-term requirements:

- `plans/001-terminology-and-domain-model.md` `### Command`.
- `plans/000-long-term-specification.md` §4.6 (Progressive disclosure).

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (accepted) —
  the catalog is the command set, and the kind lives on the form.
- `plans/adrs/ADR-0045-command-syntax-and-execution-authority.md` (accepted).

Primary class: **capability**.

## 1. Objective

One name per surface: `/agents`, `/edit`, `/tool`, `/tasks` and `/test` become the
only entry points for their families, and ten spellings retire with a recorded
evidence trail. `/edit` and `/tool` start as **placeholders** whose bare form
prints its verbs and performs no effect. No delete moves into the `/tasks` box:
D6 retires `/task-del` outright, and §14 records the capability that leaves with
it rather than presenting the retirement as neutral.

## 2. Why this milestone is ready

- The nesting mechanism is established and guarded: `crates/codegg-core/src/command_catalog.rs`
  classifies per **form**, `NestedPath`-style two-level families already exist
  (`/skill promote`, `/research open`, `/lsp cache status`), and the TUI routes a
  nested form by matching the first word inside the command's arm —
  `crates/codegg-tui/src/app/mod.rs:5837`,
  `("promote", _) => promotion::dispatch_skill_promote(self, rest)`.
- Retirement is an existing, guarded mechanism:
  `docs/command-retirements.toml` records each retired spelling with the milestone
  that retired it, and `scripts/check_command_catalog_ownership.py` fails when a
  retired spelling still resolves or when an entry is stale.
- The hyphen allowlist records exactly the five names this milestone retires, each
  with the reason *there is no parent*, which this milestone removes.

## 3. Current implementation evidence

Catalog entries to retire (`crates/codegg-core/src/command_catalog.rs`):
`agent_select` `/agent` (`:1022`), `tests` `/tests` (`:1608`), `thinking`
`/thinking` (`:809`, alias `toggle-thinking`), `task` `/task` (`:1345`, alias
`/task-view`), `task_del` `/task-del` (`:1402`), `edit_undo` `/edit-undo`
(`:2470`), `edit_reapply` `/edit-reapply` (`:2489`), `edit_checkpoints`
`/edit-checkpoints` (`:2508`, aliases `/checkpoints`, `/history`), `tool_backends`
`/tool-backends` (`:2021`, aliases `/tools`, `/backends`), `tool_contracts`
`/tool-contracts` (`:2527`).

Call sites, verified by exact-literal search over the whole tree:

| Name | Files |
|---|---|
| `/agent` | `command_catalog.rs`, `command_tree.rs:567` (a resolver test), `command.rs`, `app/slash_completion_tests.rs` (2), `app/state/observe.rs:771` |
| `/tests` | `command_catalog.rs`, `command.rs`, `app/mod.rs:6004` (`B::Tests`), `commands/test.rs:354` (`dispatch_tests`) |
| `/thinking` | `command_catalog.rs`, `command.rs`, `app/mod.rs:5919` (`B::Thinking`), `commands/transcript.rs:26` (`dispatch_thinking`) |
| `/task` | `command_catalog.rs`, `command.rs`, `app/slash_completion_tests.rs` |
| `/task-del` | `command_catalog.rs`, `command.rs`, `app/mod.rs:5950`, `commands/tasks.rs:783`, `app/state/observe.rs:821`, `app/command_argument_tests.rs:61` |
| `/edit-undo` | `command_catalog.rs`, `command.rs` (5), `app/state/observe.rs:787` |
| `/edit-reapply` | `command_catalog.rs`, `command.rs` (5), `app/state/observe.rs:788` |
| `/edit-checkpoints` | `command_catalog.rs`, `command.rs` (8), `app/state/observe.rs:789-791` |
| `/tool-backends` | `command_catalog.rs`, `command.rs`, `docs/command-hyphen-allowlist.toml` |
| `/tool-contracts` | `command_catalog.rs`, `command.rs` (5), `app/state/observe.rs:792` |

**`/tasks` and `/task-del` do not address the same object, and `/task-del` is the
only path to its effect.** `/task-del <id>` sends `TuiCommand::DeleteTask { id }`
(`commands/tasks.rs:783-793`), described as a background task or schedule id. That
request is the variant's **only** producer, and `start_delete_task` (`:310`)
resolves the id and sends the daemon command `task_del` (`:367`), answered with
`CoreResponse::ScheduleDeleted` (`src/core/daemon.rs:5761`). The `/tasks` box's
rows are `TaskViewRow { work_order, occurrence }`
(`app/state/work_orders.rs:580-583`), they carry no schedule id, and its `x`
already means cancel (`components/dialogs/task_view.rs:328-331`). Nothing else
reaches `ScheduleDeleted`: the TUI's one other mention is an exhaustive match arm
in a test-only helper (`commands/sessions.rs:2006`). Retiring the spelling
therefore orphans `TuiCommand::DeleteTask`, `start_delete_task` and two tests, and
removes the last surface path to deleting a durable schedule. D6 accepted that
removal; §14 and §15 record it.

**`/tests` has no live source.** `TuiSessionState::from_events` has no production
caller, so the test state it renders is permanently `Unknown` — recorded as one of
M007-H's four confirmed defects in `plans/registry.md`.

**`/thinking` works but appears not to.** It toggles `ui_state.show_thinking`
(`commands/transcript.rs:26`), which gates rendering of **expanded** reasoning
bodies (`components/messages.rs:2381`, `:2395`); every reasoning block starts
collapsed (`:940`), so the toggle changes nothing a user can see without first
expanding a block.

## 4. Invariants that must not regress

- **I1 the catalog is edited first.** A spelling that leaves the TUI but stays in
  the catalog fails the ownership guard; a spelling that leaves the catalog but
  stays in the TUI fails it the other way.
- **I2 a retirement is evidenced.** Every retired name carries a `milestone` that
  names this plan, and no retired name resolves.
- **I3 nothing is lost silently.** Each retirement is paired with a surviving path
  to the same effect, a recorded statement that the effect was empty, or — for
  `/task-del` alone — a recorded statement that the owner accepted the loss (D6).
  **A decided removal is not the same as no loss**, and this milestone does not
  claim the invariant holds by redefining it.
- **I4 the top-level count is measured, not asserted.**
  `plans/implementation/command-hierarchy-and-completion/005-top-level-budget.md`
  records the count with its method; the census is re-run, not estimated.
- **I5 `/test` is untouched.** `/tests` and `/test` are different commands; the
  supervised test runner keeps its behaviour.

## 5. Scope

**In:** the catalog, the TUI command table and its actions, the daemon effect
table, the retirement manifest, the hyphen allowlist, the top-level census, the
plumbing `/task-del` alone produced, every test and doc that names a retired
spelling.

**Out:** `/plan` (shares the empty-state source but was not requested); a delete
key in the `/tasks` box, which D6 decided against; `/schedules`; the `/lsp`
family; the catalog's `CommandKind` model itself.

## 6. Required production changes

**Catalog** (`crates/codegg-core/src/command_catalog.rs`)

- Add `edit` with `name: "/edit"`: a bare placeholder form (D1) and the verbs
  `undo`, `reapply`, `checkpoints`. The verbs are daemon effects carrying the
  descriptions the retired entries carry today.
- Add `tool` with `name: "/tool"`: a bare placeholder form (D2) and `backends`,
  `contracts`, both frontend effects.
- **A placeholder is a usage arm, not a silent success.** The bare form sets
  `argument_required: true` with an `argument_hint` naming its verbs, so `/edit`
  alone is refused and the refusal lists the parent's forms, which is how a form
  that needs a subcommand already behaves. `/skill` is the precedent for one
  descriptor mixing a frontend `""` form with daemon-effect verbs
  (`command_catalog.rs:922-952`). `scripts/check_command_argument_contract.py`
  decides whether the bare form may instead be omitted; if it requires one, this
  is the encoding.
- Remove the ten retired descriptors. Bump `version` once for this milestone.

**Retirement and allowlist**

- `docs/command-retirements.toml`: ten entries, `milestone =
  "command-surface-and-dialog-management-corrective/M003"`. The three
  `/edit-checkpoints` aliases and the two `/tool-backends` aliases retire with
  their commands and are recorded separately, because the guard checks spellings
  rather than identities.
- `docs/command-hyphen-allowlist.toml`: delete the five `[[allowlisted_name]]`
  entries whose reason is *no parent command*. Leave `/expand-all`,
  `/review-change`, `/security-review`, `/stop-observing`, `/subagent-send` and
  `/tui-stats` alone.

**TUI**

- `crates/codegg-tui/src/command.rs`: remove the ten `Command` rows and their
  `BuiltinSlashAction` variants; add `/edit` and `/tool` rows.
- `crates/codegg-tui/src/app/mod.rs`: add `("undo" | "reapply" | "checkpoints",
  rest) => ...` under the `edit` arm and `("backends" | "contracts" | _) => ...`
  under the `tool` arm, following `:5837`. Delete the `B::Tests`, `B::Thinking`
  and `B::TaskDel` arms (`:6004`, `:5919`, `:5950`).
- `crates/codegg-tui/src/commands/transcript.rs`: delete `dispatch_thinking` and
  `ui_state.show_thinking`; expanded reasoning bodies are always rendered, and
  per-block disclosure plus `/expand-all` remain the controls (D3).
- `crates/codegg-tui/src/commands/test.rs`: delete `dispatch_tests`.
- `crates/codegg-tui/src/commands/tasks.rs`: delete `dispatch_task_del` (`:783`)
  and `start_delete_task` (`:310`). `task_delete_request` is shared with a second
  task operation (`:436`), so keep the slot if that operation still uses it and
  remove only the delete-specific uses.
- `crates/codegg-tui/src/app/commands.rs`: delete `TuiCommand::DeleteTask`
  (`:276`), whose only producer was `/task-del`.
- `crates/codegg-tui/src/runtime/command_dispatch.rs`: delete its arm (`:788`).
  The repo forbids `#[allow(dead_code)]`, so keeping a variant with no producer is
  not an option.
- `crates/codegg-tui/src/app/state/observe.rs`: update the observation list
  (`:769-822`).

**Daemon** (`src/core/daemon_commands.rs`)

- Move the three `/edit-*` effect arms to the nested form paths and delete the
  `agent`, `tests`, `thinking`, `task` and `task_del` arms.

## 7. Ordered work packages

**WP1 — the catalog and the retirements, in one commit.** Intent: the guard can
see the whole change at once. Acceptance: the ownership guard exits 0, and a test
asserts each of the fifteen retired spellings fails to resolve.

**WP2 — `/edit`.** Acceptance: `/edit` prints `undo`, `reapply` and `checkpoints`
and performs no effect (D1); the three verbs reach the effects the retired names
reached, proved by the existing focused tests ported to the new spellings.

**WP3 — `/tool`.** Acceptance: `/tool` prints `backends` and `contracts` and
performs no effect (D2); the two verbs render what the retired names rendered.

**WP4 — the deletions.** `/agent`, `/tests`, `/thinking`, `/task`, `/task-del`,
and the plumbing `/task-del` alone produced (`TuiCommand::DeleteTask`,
`start_delete_task`, its dispatch arm, its tests). Acceptance: each surface's
remaining path is named in the milestone notes; `Ctrl+A` still switches agents;
`/test` unchanged; expanded reasoning still renders; no `#[allow(dead_code)]` is
added and the workspace still builds without one.

**WP5 — the census.** Acceptance: `005-top-level-budget.md` carries the
re-measured count with its method.

## 8. Failure, cancellation, restart, contention semantics

- A retired spelling typed by a user must fail as an unknown command, not as a
  no-op. That is the guard's assertion and also a user-visible acceptance item.
- A placeholder form cannot be interrupted into an effect, because it has none:
  `/edit` and `/tool` open no box and change no state.

## 9. Compatibility and migration

- This is a breaking spelling change for scripts and habits. It is accepted by the
  owner, and it is recorded in the retirement manifest so the loss is auditable
  rather than silent.
- No alias is kept for a retired spelling: an alias would keep the duplicate alive
  under another name, which is the defect this milestone removes.
- No storage or wire change. The catalog `version` bump is the only compatibility
  signal, and a `CommandExecute` carrying the old version is refused as stale by
  design.

## 10. Required tests

- `crates/codegg-core/src/command_tree.rs`: replace the `resolve("/agent")` test
  with one that resolves `/edit undo` to `edit`'s `undo` form, and one that
  resolves each retired spelling as unknown.
- `crates/codegg-tui/src/command_route_tests.rs`: update the form table (`:62`,
  `:75` pattern) and **delete** the `task_del` route test (`:551-557`), whose
  command no longer exists.
- `crates/codegg-tui/src/app/command_argument_tests.rs:61`: delete the
  `task_del_receives_the_id` test with its command.
- `crates/codegg-tui/src/commands/dispatch_tests.rs:310`: the queued-`DeleteTask`
  assertion goes with the variant.
- A test per placeholder that the bare form prints its verbs and performs no
  effect. A placeholder is behaviour, so it is asserted rather than assumed.
- `crates/codegg-tui/src/app/slash_completion_tests.rs`: the `/agent` and `/task`
  expectations.
- A test that the guard's retirement list and the catalog are disjoint (the guard
  already asserts it; the focused suite must run it).

## 11. Required verification commands

```bash
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_command_catalog_ownership.py --self-test
python3 scripts/check_command_argument_contract.py
python3 scripts/check_frontend_action_set.py
python3 scripts/command_surface_census.py
cargo test -p codegg-core --lib -- command
cargo test -p codegg-tui --lib -- command
cargo test -p codegg --lib -- daemon_commands
cargo clippy -p codegg-core -p codegg-tui -p codegg --lib --tests -- -D warnings
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/command.md`: the family list and the nesting examples.
- `docs/tui.md`: every retired spelling in a key list, and the `/tasks` delete key.
- `plans/implementation/command-hierarchy-and-completion/005-top-level-budget.md`:
  the measured count and the shortened hyphen allowlist.
- `CHANGELOG.md`: one entry listing the ten retirements and the two new parents.
- `docs/comment-budget.toml`: re-bank if needed.

## 13. Acceptance criteria (externally observable)

1. `/edit` prints `undo`, `reapply` and `checkpoints` and performs no effect; the
   three verbs work; the three hyphenated spellings do not.
2. `/tool` prints `backends` and `contracts` and performs no effect; the two verbs
   work; the two hyphenated spellings do not.
3. `/agents` opens the management surface and `/agent` is unknown.
4. `/tests` and `/thinking` are unknown; `/test` runs a supervised suite.
5. `/tasks` opens the box and `/task` and `/task-del` are unknown. **The box gains
   no delete key** (D6), so a durable schedule can no longer be deleted from any
   surface; that is a decided removal and this item states it rather than leaving a
   reader to discover it.
6. The ownership guard exits 0 and its `--self-test` exits 0.

## 14. Stop conditions

- **The schedule-delete loss is accepted, not repaired.** Do not invent a replacement
  key, do not re-attach `task_del` to the `/tasks` box, and do not write that no
  capability was lost. Record the removal with the chain in §3.
- If a placeholder cannot be expressed without an effect — if
  `check_command_argument_contract.py` demands a bare form that must do something —
  stop and report rather than giving `/edit` or `/tool` a silent success.
- If removing `show_thinking` changes a rendering test in a way that hides
  content, stop: that would be a capability loss, not a simplification.
- If the guard requires a retired name to be absent from the roadmap as well as
  the catalog, record it rather than editing history.

## 15. Closure evidence required

The guard output; the retirement manifest diff; a live session transcript typing
one retired spelling and getting an unknown-command answer; a transcript showing
`/edit` and `/tool` printing their verbs and changing nothing; the re-measured
top-level count; the milestone note recording that durable-schedule deletion left
the product with `/task-del`; `verify.sh quick` exit 0.

## 16. Handoff notes

- `/checkpoints` and `/history` are aliases of the retired `/edit-checkpoints`.
  Recommend retiring both rather than re-attaching them to `/edit`: `/history`
  reads as session history in a tree that also has `/timeline`.
- `scripts/check_execution_ownership.py` contains the literal `/tests` twice. Both
  are **path** fragments (`src/` + `/tests`), not the command. Do not edit it.
- The catalog `version` is bumped once here and once by M005. If both land in one
  commit, one bump covers both; two bumps in one commit would skip a version.
- `resolve_schedule_id` and `request_workspace_schedules` (`commands/tasks.rs`) are
  used by the delete path and possibly by pause/resume. Grep before deleting either:
  a shared helper removed with its first caller breaks the second.
- The two placeholders are deliberately inert, and the catalog is where that is
  visible. An implementer who gives `/edit` or `/tool` a default effect has
  reopened D1 or D2 rather than finished them.
