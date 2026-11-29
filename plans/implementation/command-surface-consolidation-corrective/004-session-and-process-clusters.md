# Command Surface Consolidation Milestone 004 — Session and Process Clusters

Status: ready for handoff
Repository baseline: `cf2edc632` (2026-11-29)

Source roadmap: `plans/subsystems/command-surface-consolidation-corrective-addendum.md` §4.3 (the `/terminal`, `/chat`, `/shell`, `/memory` blocks), §7 M004

Long-term requirements:

- `plans/000-long-term-specification.md` — the command-catalog ownership clause.
- `plans/001-terminology-and-domain-model.md` — `### Command`.

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (accepted).
- `plans/adrs/ADR-0057-daemon-plugin-catalogue-ownership.md` (accepted) — the `/plugin` kind split, which this milestone does not touch.

Primary class: **capability**.

## 1. Objective

Reduce four clusters from 38 rows to 11 identities — `/terminal` 13 → 3, `/chat` 12 → 3,
`/shell` 7 → 2, or 1 if D2 removes `/shell-rerun`, `/memory` 6 → 3 — with each survivor served or
declared as a frontend effect, and each deletion leaving its capability reachable.

## 2. Why this milestone is ready

- M001 landed the census and the guard, so the result is measurable rather than argued.
- M002 landed its first round and plan `002` owns the classification rule this milestone
  applies: **serve** when the effect is daemon-side and a typed request already carries it,
  otherwise **reclassify** to `FrontendEffect` with a declared action. M004 must not invent a
  third rule.
- Every fold target except one already exists as a catalog id (§3, correction C1).
- No protocol variant, no storage, no migration.

## 3. Current implementation evidence, and four corrections to §4.3

Measured by the census at this baseline. The four corrections below are **not** plan
commentary: each is a defect in the disposition table that would make the milestone
unexecutable as written, so the plan records it where the implementer will read it.

### `/terminal` (13 rows)

| Row | Kind | Served | Disposition |
|---|---|---|---|
| `/terminal` | DaemonEffect | **0/1** | keep, and **serve** — see C3 |
| `/terminal-attach` | DaemonEffect | 1/1 | fold as `/terminal attach` |
| `/terminal-resume` | DaemonEffect | 1/1 | fold as `/terminal resume` |
| `/terminal-list` | DaemonEffect | 1/1 | keep `/terminal-list` |
| `/terminal-send` | DaemonEffect | 1/1 | keep `/terminal-send` |
| `/terminal-focus` | FrontendEffect | frontend | fold as `/terminal focus` |
| `/terminal-show` | FrontendEffect | frontend | fold as `/terminal show` |
| `/terminal-clear` | DaemonEffect | 0/1 | delete |
| `/terminal-create` | DaemonEffect | 0/1 | delete |
| `/terminal-detach` | DaemonEffect | 0/1 | delete |
| `/terminal-remove` | DaemonEffect | 0/1 | delete |
| `/terminal-resize` | DaemonEffect | 0/1 | delete |
| `/terminal-terminate` | DaemonEffect | 0/1 | delete |

The fold list is **mixed-kind**: `attach` and `resume` are daemon effects, `focus` and `show`
are frontend effects. This works only because `CommandForm` carries its own `kind` and
`capability` (hierarchy M001); a family that inherits the parent's kind would silently
reclassify two frontend forms into daemon forms the daemon does not serve.

### `/chat` (12 rows)

| Row | Kind | Served | Disposition |
|---|---|---|---|
| `/chat` | FrontendEffect | frontend | keep |
| `/chat-read` | DaemonEffect | 1/1 | keep |
| `/chat-send` | DaemonEffect | **0/1** | keep; disposition owned by plan `002` — see C5 |
| `/chat-history` | DaemonEffect | 1/1 | reclassify: the panel's own refresh |
| `/chat-sync` | DaemonEffect | 1/1 | reclassify: the panel's own reconcile |
| `/chat-action-list` | DaemonEffect | 1/1 | fold as `/chat actions` |
| `/chat-reply` | DaemonEffect | 0/1 | delete |
| `/chat-edit` | DaemonEffect | 0/1 | delete |
| `/chat-redact` | DaemonEffect | 0/1 | delete |
| `/chat-composing` | DaemonEffect | 0/1 | delete |
| `/chat-action-task` | DaemonEffect | 0/1 | delete |
| `/chat-action-review` | DaemonEffect | 0/1 | delete |

### `/shell` (7 rows) — correction C1

| Row | Kind | Served | Disposition |
|---|---|---|---|
| `/shell-show` | DaemonEffect | 1/1 | fold under the new `/shell` |
| `/shell-expand` | DaemonEffect | 1/1 | fold under the new `/shell` |
| `/shell-kill` | DaemonEffect | 1/1 | fold under the new `/shell` |
| `/shell-rerun` | DaemonEffect | 1/1 | survives **iff** D2 passes (§3, C2) |
| `/shell-list` | FrontendEffect | frontend | delete: the transcript already lists them |
| `/shell-ask` | DaemonEffect | 0/1 | delete |
| `/shell-include` | DaemonEffect | 0/1 | delete |

### `/memory` (6 rows, all served) — correction C4

| Row | Kind | Served | Disposition |
|---|---|---|---|
| `/memory` | DaemonEffect | 1/1 | keep, absorbing `list`, `forget`, `consolidate` as forms |
| `/memory-search` | DaemonEffect | 1/1 | keep |
| `/memory-remember` | DaemonEffect | 1/1 | keep |
| `/memory-list` | DaemonEffect | 1/1 | fold as `/memory list` |
| `/memory-forget` | DaemonEffect | 1/1 | fold as `/memory forget` |
| `/memory-consolidate` | DaemonEffect | 1/1 | fold as `/memory consolidate` |

**C1 — `/shell` has no parent row.** §4.3 keeps '`/shell` with `show`, `expand`, `kill` forms',
but the census has no `shell` catalog id: the seven rows are all child ids. This milestone
therefore **creates** `/shell` and moves three effect keys onto it. That is a new identity, not
a fold, and it needs a summary, a kind, a capability and a wire-visible name like any other.

**C2 — D2 is a security question with a measurement, not an opinion, and it moves the
target from 11 to 10.** `/shell-rerun` is
served (`1/1`) and re-executes a previous command. It survives only if it passes the same
approval preflight the first run did — `dispatch_shell_rerun` in
`crates/codegg-tui/src/app/mod.rs` and the `TuiCommand::ShellRerun` arm in
`crates/codegg-tui/src/runtime/command_dispatch.rs`. If the rerun reaches the process without
the preflight, it is removed as a security defect and the cluster lands at two identities.

**C3 — keeping `/terminal` means serving it.** The row is unserved today: its handler opens or
focuses the panel and issues a raw `InteractiveProcess*` request. §4.3 keeps it, so it needs an
effect-table row — or a reclassification to `FrontendEffect`, which is the cheaper honest
answer if the panel is the only caller. Choose one and record which.

**C4 — `/memory consolidate` is already fixed.** §4.3 says 'either serve it or drop it'; the
memory workstream served it (`MemoryConsolidate`, landed as `aeaf4e39a`). The census reads
`1/1`. This milestone only folds it; re-deciding it would reopen a closed milestone's work.

**C5 — `/chat-send` is not decided here.** It is unserved and plan `002` carries it as an open
item with an explicit rule (one `CoreRequest` per `command.execute`; ensure-then-send is two).
M004 folds or deletes around it and leaves its classification to that plan. Deleting it here
would pre-empt a decision this plan does not own.

## 4. Invariants that must not regress

- **I1 one catalog**; no second command list in any frontend.
- **I2 per-form kind and capability.** A mixed-kind family must not inherit the parent's kind.
  This is the invariant C1 and the `/terminal` fold both press on.
- **I3 a frontend effect launches no process.** `FrontendAction` dispositions admit
  `NonMutating` and `ProcessLaunching` only; a reclassified form that would mutate through the
  daemon is not a frontend effect.
- **I4 the raw paths stay.** `InteractiveProcess*` requests are still issued by the panel and
  the route; the catalog stops *claiming* a path it does not use.
- **I5 no capability loss** without a recorded reason.

## 5. Scope

**In:** the 38 rows in the four tables; the effect-table keys for every fold; the
`FrontendAction` variants the two `/chat` reclassifications need; the `BuiltinSlashAction`
collapse for these ids; the census exemptions these rows own.

**Out:** `/lsp` and the review surface (M003). New `CoreRequest` variants (M007). `/plugin`,
whose ADR-0057 split is settled and healthy. `/fork` and `/variants`: they are stubs, and §4.4
assigns their resolution to this milestone — treat them as a separate work package that
deletes or implements them, not as part of a cluster.

## 6. Required production changes

**Catalog.** 28 of the 38 rows stop being rows, and the arithmetic must close:
**15 deleted** (`/terminal` 6: clear, create, detach, remove, resize, terminate; `/chat` 6:
reply, edit, redact, composing, action-task, action-review; `/shell` 3: list, ask, include),
**11 folded** into a parent form (`/terminal` 4: attach, resume, show, focus; `/chat` 1:
action-list; `/shell` 3: show, expand, kill; `/memory` 3: list, forget, consolidate), and
**2 reclassified** to frontend effects (`/chat-history`, `/chat-sync`). 15 + 11 + 2 = 28.

Survivors: `/terminal` 3 (`terminal`, `terminal-list`, `terminal-send`), `/chat` 3 (`chat`,
`chat-read`, `chat-send`), `/memory` 3 (`memory`, `memory-search`, `memory-remember`), `/shell`
2 if D2 passes (`shell`, `shell-rerun`) or 1 if it does not. That is **11 identities**, which is
§7 M004's target, or **10** when D2 removes the rerun. §4.3's '3 if D2 keeps `/shell-rerun`'
would make twelve and is a miscount: keeping the rerun does not add a sixth family member,
because the two survivors are the new parent and the rerun itself.

Create the `/shell` parent. Add forms with the right `kind` per form. Bump the catalog version
once.

**Daemon effect table.** Move **10** effect keys onto parents (`/terminal` 4, `/shell` 3,
`/memory` 3); a fourth `/terminal` key appears only if C3 answers 'serve it' rather than
'reclassify it'. Drop the keys for the **15** deleted ids. A key that is moved and a key that is
dropped are different edits, and counting them together is how a fold ends up half-done.

**Frontend actions.** Two new `FrontendAction` variants for the `/chat` reclassifications, each
with a non-mutating disposition; `check_frontend_action_set.py` requires every frontend form to
map to exactly one declared action and every action to serve at least one form, so the mapping
and the form list land together.

**TUI.** Collapse `BuiltinSlashAction` for the affected ids and pass the resolved form into
`dispatch_builtin_command`. Delete the handler arms whose ids are gone; a surviving arm for a
deleted id is dead code the guard cannot see.

## 7. Ordered work packages

**WP1 — D2 first.** Intent: measure the rerun preflight before anything is deleted, because
its answer changes the target count. Acceptance: a recorded finding — either the rerun routes
through `CommandPreflight`/approval like the first run, or it does not and `/shell-rerun` is
added to the delete list.

**WP2 — `/memory`.** Intent: 6 → 3. It is the only cluster where every row is served, so it is
the cheapest proof that a fold keeps an operation. Acceptance: `list`, `forget`, `consolidate`
resolve as forms and each builds the request it built before.

**WP3 — `/shell`.** Intent: create the parent and fold three. Acceptance: `/shell show`,
`/shell expand`, `/shell kill` serve; `/shell-list`, `/shell-ask`, `/shell-include` are gone;
`/shell` itself lists its forms.

**WP4 — `/terminal`.** Intent: 13 → 3 with the mixed-kind fold. Acceptance: two daemon folds
(`attach`, `resume`) and two frontend folds (`show`, `focus`) resolve, each keeping its kind; C3's
answer is implemented and stated in the closure record.

**WP5 — `/chat`.** Intent: 12 → 3. Acceptance: `/chat actions` serves; the two reclassifications
carry declared non-mutating actions; the six protocol verbs are gone; `/chat-send` is untouched
or resolved exactly as plan `002` decided.

**WP6 — the stubs.** Intent: `/fork` and `/variants` either implemented or deleted. Acceptance:
the census reports no `stub` entry.

**WP7 — exemptions and docs.** Acceptance: the guard is green with no entry naming a row this
milestone removed.

## 8. Failure, cancellation, restart, and contention semantics

The terminal folds re-point requests that already exist; `terminal_attach`'s re-entry into the
dispatch pre-routers is a deliberate path (`dispatch_command_effect` routes Chat, Team,
Interactive, HumanShell and Work Orders back through `handle_request_for_client` so a command
effect reaches them instead of falling through to `unimplemented`). Do not 'simplify' that
re-entry: it is what makes a served terminal form run at all.

Contention is at `command_catalog.rs` and `daemon_commands.rs`. No M003 or hierarchy writer may
hold either file concurrently.

## 9. Compatibility and migration

No legacy spelling; a retired id resolves to `Resolution::Unknown`. The catalog version bump
refuses a stale frontend's `CommandExecute`. No storage change, no migration.

## 10. Required tests

- One test per fold asserting the **request built**, not that a handler ran: `build_inner_request`
  for the new key returns the same `CoreRequest` the old key did.
- Mixed-kind assertion: `/terminal`'s daemon forms are daemon effects and its frontend forms are
  frontend effects, in one family.
- Deletion: 17 ids resolve to nothing.
- Frontend action coverage: both new actions map from a form and from nothing else.
- Stubs: `/fork` and `/variants` are absent or implemented, and the census agrees.
- Guard self-test unchanged and green.

## 11. Required verification commands

```bash
python3 scripts/command_surface_census.py --json
python3 scripts/check_command_catalog_ownership.py               # and --self-test
python3 scripts/check_frontend_action_set.py
python3 scripts/check_audit_coverage.py
cargo test -p codegg-core -- command_catalog
cargo test -p codegg --lib daemon_commands
cargo test -p codegg-tui -- completion
cargo test -p codegg-tui --test tui_render
cargo fmt --all -- --check
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/command.md` — the four clusters' surviving forms and the mixed-kind family rule.
`docs/tui.md` — the panel verbs that are no longer slash commands, and where they live.
§4.3 of the addendum — record C1–C5 as applied. The registry row and §12.

## 13. Acceptance criteria

1. `/terminal` is 3 identities, `/chat` 3, `/memory` 3, `/shell` 2 or 1 — 11 total, or 10 if D2
   removes the rerun.
2. Every surviving form is served, or is a declared frontend effect with a non-mutating action.
3. No deleted row's capability is unreachable.
4. The four corrections C1–C5 are recorded as resolved, each with the evidence that resolved it.
5. `scripts/verify.sh quick` exits 0.

## 14. Stop conditions

- **S1.** D2 fails: stop WP3, remove `/shell-rerun`, and land the cluster at 2 identities. Do not
  keep a rerun that skips preflight as 'consolidation debt'.
- **S2.** A fold cannot preserve the operation because the old handler reads session state the
  form path cannot carry. Report the row; do not serve a form that does less.
- **S3.** C3's answer requires a new `CoreRequest` for the terminal open/focus path. Stop: M007
  owns new variants, and `/terminal` may instead be reclassified.
- **S4.** The census and §4.3 disagree again. The census wins; correct the table in the same
  change and list the correction in the closure record.

## 15. Closure evidence required

`plans/closure/command-surface-consolidation-corrective/004-status.md`: before/after rows per
cluster; the D2 finding with the code path it was read from; C1–C5 with their resolutions; the
request-equivalence test output for every fold; guard output; `verify.sh quick` labelled local.
Without hosted CI the record is `conditionally closed`.

## 16. Handoff notes

Start with WP2 (`/memory`). It is fully served, so a fold that breaks the request shows up as a
test failure with no classification question attached — the cleanest place to learn the
mechanism before touching a cluster where a mistake and a reclassification look alike.

The tempting shortcut is to keep a deleted id as an alias so the old spelling still works.
Do not: an alias keeps the second name in the resolver, which is the crowding this workstream
exists to remove, and the owner rejected legacy support explicitly.
