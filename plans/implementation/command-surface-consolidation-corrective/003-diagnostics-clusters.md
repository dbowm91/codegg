# Command Surface Consolidation Milestone 003 — Diagnostics Clusters

Status: ready for handoff
Repository baseline: `cf2edc632` (2026-11-29)

Source roadmap: `plans/subsystems/command-surface-consolidation-corrective-addendum.md` §4.3 (the `/lsp` block), §4.4, §7 M003

Long-term requirements:

- `plans/000-long-term-specification.md` — the command-catalog ownership clause.
- `plans/001-terminology-and-domain-model.md` — `### Command`.

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (accepted).
- `plans/adrs/ADR-0056-daemon-lsp-command-and-runtime-control-surface.md` (accepted).

Primary class: **capability**.

## 1. Objective

Reduce the `/lsp` cluster from 26 catalog rows to one id carrying its forms, and the review
surface from eight names to three workflows, without losing a capability that works today.
Every surviving form executes through `command.execute`; every removed row's capability is
still reachable from a panel, a keybinding, or another command's form.

This milestone **deletes and folds nothing else**. `/terminal`, `/chat`, `/shell` and
`/memory` are M004; the three effect route gaps are M007; the two unpopulated
`CommandAction` arms are M005.

## 2. Why this milestone is ready

- **The measurement exists.** `scripts/command_surface_census.py` derives the row set from
  the registry, the catalog, the dispatch arms and the effect table, and
  `python3 scripts/check_command_catalog_ownership.py` fails when they disagree. M003 can
  therefore prove its own result instead of asserting it.
- **The disposition is written and its arithmetic closes.** §4.3 lists 10 keep-as-form, 7
  under decision D1, and 9 delete: 10 + 7 + 9 = 26, which is the measured row count.
- **D1 resolves to *fold*, not delete.** The owner accepted §4.3 as written on 2026-11-28.
  That sentence does not itself pick between §4.3's two D1 options, so the plan fixes the
  reading the next milestone requires: hierarchy M004 groups the resulting `/lsp` forms
  under `preview`/`server`/`cache`/`repair`/`review`, and a name that was deleted cannot be
  grouped. Deleting working agent workflows is also a capability removal, and no accepted
  decision authorizes one. Stop condition S2 records the alternative.
- **`/lsp-preview-apply` is unserved, not broken.** It dispatches today through
  `change_review::dispatch_lsp_preview_apply`, the single construction site of
  `CoreRequest::LspPreviewApply`. Deleting it is a duplicate judgement, not a repair.
- No protocol variant is added, no storage changes, and the wire shape keeps
  `(command_id, form, argument)`.

## 3. Current implementation evidence

Measured at this baseline by the census. Every `/lsp` row declares exactly one form and it is
the empty form, so a fold here is a re-key rather than a rewrite of an existing form path.

**Every form this milestone writes is flat — one token.** `cache-clear`, not `cache clear`. The
nesting is hierarchy M004's work, and it is a second edit to the same keys: M003's job is one id
with flat forms, M004's is to regroup those flat forms under `cache`/`repair`/`review`. Writing
the grouped spelling here would make M004 a no-op and would ship the grouping before anyone
measured whether the flat set was right.

| Row | Served | Disposition |
|---|---|---|
| `/lsp-cache-clear` | 1/1 | keep as the flat form `cache-clear` |
| `/lsp-cache-status` | 1/1 | keep as the flat form `cache-status` |
| `/lsp-capabilities` | 1/1 | keep as `/lsp capabilities` |
| `/lsp-context-diagnostics` | 1/1 | keep as the flat form `context-diagnostics` |
| `/lsp-errors` | 1/1 | keep as `/lsp errors` |
| `/lsp-restart` | 1/1 | keep as `/lsp restart` |
| `/lsp-root` | 1/1 | keep as `/lsp root` |
| `/lsp-servers` | 1/1 | keep as `/lsp servers` |
| `/lsp-status` | 1/1 | keep as `/lsp status` |
| `/lsp-stop` | 1/1 | keep as `/lsp stop` |
| `/lsp-call-neighbors` | 1/1 | D1 — fold as the flat form `call-neighbors` |
| `/lsp-cross-repair` | 1/1 | D1 — fold as the flat form `cross-repair` |
| `/lsp-impact` | 1/1 | D1 — fold as the flat form `impact` |
| `/lsp-interface` | 1/1 | D1 — fold as the flat form `interface` |
| `/lsp-repair-local` | 1/1 | D1 — fold as the flat form `repair-local` |
| `/lsp-review-file` | 1/1 | D1 — fold as the flat form `review-file` |
| `/lsp-test-repair` | 1/1 | D1 — fold as the flat form `test-repair` |
| `/lsp-doctor` | 0/1 | delete |
| `/lsp-preview` | 0/1 | delete |
| `/lsp-preview-apply` | 0/1 | delete (duplicate of `/review-change` apply) |
| `/lsp-preview-clear` | 0/1 | delete |
| `/lsp-preview-refresh` | 0/1 | delete |
| `/lsp-previews` | 0/1 | delete |
| `/lsp-repair-hunk` | 0/1 | delete |
| `/lsp-review-diff` | 0/1 | delete (overlaps `/review`) |
| `/lsp-security-review` | 0/1 | delete (overlaps `/security-review`) |

Review surface, eight names for three workflows: `/review` (a **Dialog** row, outside the
catalog guard — M005 owns its catalog coverage, not this milestone), `/review-change`,
`/diff`, `/security-review`, `/security-review-show`, `/security-review-cancel`, plus the
dead `/lsp-review-diff` and `/lsp-security-review` above.

**The `review` id is already taken** (`command_catalog.rs:1913`): `command_id: "review"` is
`/review-change`, with `/preview-review` as its alias. The `Dialog::Review` row therefore
cannot enter the catalog under that id. This plan resolves it by **folding the dialog into the
existing id as a form** rather than minting a second id: the dialog is a view of the same
subject `/review-change` already reviews, and a second id would add a top-level name the
hierarchy budget is trying to remove. Consequence: M005's out-of-guard set is **six**, not
seven. If WP4 finds the resulting spelling wrong, the fallback is a distinct id recorded as a
deviation — never a rename of the existing `review` id.

The duplicate `/stats` + `/tui-stats` row also belongs to this milestone (§4.4). The
**descriptor is already correct** — `tui_stats` carries `name: "/stats"` and
`aliases: ["/tui-stats"]` — so the defect is a second *composer row* spelling the alias, not a
duplicate descriptor. The work is deleting the row, not restructuring the catalog.

## 4. Invariants that must not regress

- **I1 one catalog.** No second command list appears in the TUI or the desktop; the guard's
  rule 3 keeps it that way.
- **I2 per-form authorization.** A form carries its own `capability`; collapsing a family
  must not inherit a parent's capability. `CommandForm::capability` is already per-form
  (hierarchy M001).
- **I3 the daemon refuses an unserved form.** A form the frontend can type but the daemon
  does not serve is a typed refusal, never an execution.
- **I4 no capability loss.** Every deleted row's effect is still reachable.
- **I5 `/stop` and `/start` are untouched.** Their defects belong to a separate corrective.

## 5. Scope

**In:** the 26 `/lsp` rows; the review surface's five live names; the `/tui-stats` duplicate;
the effect-table keys for every surviving `/lsp` form; the `BuiltinSlashAction` collapse for
these ids; the census exemption entries these rows own.

**Out:** `/terminal`, `/chat`, `/shell`, `/memory` (M004). New `CoreRequest` variants (M007).
The six other `Dialog`/`Template` arms (M005); `/review`'s catalog membership is **here**, as
a form of `review` (§3). Popup ordering, level behaviour and the top-level budget (hierarchy
M002/M005). Any change to what an LSP operation does when it runs.

## 6. Required production changes

**Catalog (`crates/codegg-core/src/command_catalog.rs`).** Delete the nine unserved ids.
Give `/lsp` seventeen forms carrying the summaries their rows already have. Add `review` and
`security` forms to the review merge, and fold the `Dialog::Review` row in as a form of the
existing `review` id rather than minting a second one (§3). Delete the second `/tui-stats`
composer row: the `tui_stats` descriptor already names `/tui-stats` as an alias, so the
catalog needs no change for the duplicate. Bump the catalog version once.

**Daemon effect table (`src/core/daemon_commands.rs`).** `build_inner_request` is keyed by
`(command_id, form)`. A fold **moves** a key: `("lsp_status", "")` becomes
`("lsp", "status")`. `serves_form` is a probe over that function, so a fold whose key is not
moved reports `0/1` and the census shows it — the check is automatic and must be read, not
assumed.

**TUI (`crates/codegg-tui/src/command.rs`, `app/mod.rs`).** Collapse the 26 `/lsp`
`BuiltinSlashAction` variants to one, and pass the resolved form into
`dispatch_builtin_command` so the handler keeps the operation it had. The nine deleted rows
lose their handler arms rather than keeping a dead branch.

**Exemptions (`docs/command-surface-exemptions.toml`).** Remove every entry this milestone
owns: the nine unexecutable rows, the `tui_stats` duplicate, and any `/review`-cluster
`unserved_form` entry. An entry left behind is a claim that a defect survives.

## 7. Ordered work packages

**WP1 — delete the nine.** Intent: the unserved rows leave the catalog, the registry and the
dispatch arms in one change. Acceptance: the census reports 0 rows for those ids and no
`unserved_form` exemption naming them; the guard is green. The nine are exactly the ids the
census records as `unexecutable_row`, so the list needs no judgement — it is measured.

**WP2 — fold the ten.** Intent: `/lsp` gains ten forms whose effect keys carry the old
operations. Acceptance: 10/10 forms served; the handler still performs the old operation
(a test per form asserts the request the dispatch builds, not that a handler was called).

**WP3 — fold D1's seven.** Intent: the agent workflows become `/lsp` forms. Acceptance: 7/7
served; the `repair` and `review` groups exist for hierarchy M004 to nest under.

**WP4 — merge the review surface.** Intent: three workflows. Acceptance: `/review-change`
serves the whole-change patch that `/diff` served; `/security-review` carries `show` and
`cancel` as forms; `/lsp review-file` is the third; `/review`'s dialog is a form of `review`
(§3) and not a name of its own; no other review name resolves. (This plan
writes flat forms; the grouped spelling is hierarchy M004's.)

**WP5 — remove the duplicate.** Intent: one `/stats` identity. The descriptor is already
correct, so this is a row deletion, not a catalog restructure. Acceptance: the census reports
no `duplicate_identity` entry; both spellings resolve to one command.

**WP6 — exemptions and docs.** Intent: the manifest and the architecture page describe the
post-milestone tree. Acceptance: `check_command_catalog_ownership.py` green with no `/lsp` or
`/review` entries left.

## 8. Failure, cancellation, restart, and contention semantics

No runtime path changes shape: a fold re-keys a request the daemon already builds, and an LSP
operation's cancellation and restart behaviour is owned by the closed convergence roadmap.
Contention is at the file: M003 and hierarchy M004 both own `command_catalog.rs` and must not
run concurrently, and neither may run while a M002 writer holds the file.

## 9. Compatibility and migration

No legacy spelling. A retired id resolves to `Resolution::Unknown` and the composer reports an
unknown command; the catalog version bump makes a stale frontend's `CommandExecute` a typed
refusal rather than an execution of the wrong form. There is no migration step: the catalog is
compiled in, not stored.

## 10. Required tests

- Catalog shape: `/lsp` has seventeen forms, each with a summary and, where it differs from
  the command, its own capability.
- Effect parity: for every surviving `/lsp` form, `serves_form` is true — a table-driven test
  over the disposition list rather than a sample.
- Deletion: none of the nine ids resolves, and `find_by_command_id` returns `None` for each.
- Review merge: three workflows resolve; `show` and `cancel` reach the security handler.
- The duplicate: both spellings resolve to one `command_id`.
- Guard self-test still proves its detectors reject an injected defect
  (`python3 scripts/check_command_catalog_ownership.py --self-test`).

## 11. Required verification commands

```bash
python3 scripts/command_surface_census.py --json                  # 49 unserved before; row delta after
python3 scripts/check_command_catalog_ownership.py               # and --self-test
python3 scripts/check_frontend_action_set.py
python3 scripts/check_audit_coverage.py
cargo test -p codegg-core -- command_catalog
cargo test -p codegg --lib daemon_commands
cargo test -p codegg-tui -- completion
cargo fmt --all -- --check
scripts/verify.sh quick                                          # the integration gate
```

`scripts/verify.sh quick` is the gate; CI is a strict subset. Do not run `--all-features`.

## 12. Documentation updates

`architecture/command.md` — the `/lsp` form list and the review merge. The addendum's §4.3
`/lsp` block and §4.4 — record what landed and strike what is gone. The registry row and §12
status table. `docs/command-surface-exemptions.toml` as in WP6.

## 13. Acceptance criteria

1. The census reports no unserved or unexecutable row in the `/lsp` cluster.
2. `/lsp` is one catalog identity; `/lsp status`, `/lsp cache-clear`, `/lsp repair-local` and
   `/lsp review-file` each resolve to a declared form and execute.
3. Three review workflows exist where eight names did, and each executes.
4. `/stats` and `/tui-stats` resolve to one identity.
5. `check_command_catalog_ownership.py` is green and no `/lsp`, `/review` or `tui_stats`
   exemption remains in the manifest.
6. `scripts/verify.sh quick` exits 0.

## 14. Stop conditions

- **S1.** A keep-list row turns out to be unexecutable in the shipped daemon configuration.
  Report it; do not delete it under this milestone, because the delete list is fixed and an
  eleventh deletion is a new judgement.
- **S2.** The owner meant D1 as *delete*. Stop before WP3; deleting the seven is a capability
  removal that needs its own decision, and WP1/WP2/WP4/WP5 do not depend on it.
- **S3.** A fold cannot keep the operation: the old handler's behaviour depends on state the
  form path cannot carry. Report the row rather than serving a form that does less.
- **S4.** The census disagrees with the disposition table. The census wins and the table is
  corrected in the same change — the table is a plan, the census is a measurement.

## 15. Closure evidence required

A closure record at `plans/closure/command-surface-consolidation-corrective/003-status.md`
with: before/after census counts by cluster; the served-form table for all seventeen `/lsp`
forms; the three review workflows with the command that proves each; the guard output; and
`scripts/verify.sh quick` labelled as local. Hosted CI is required for `closed`; without it the
record is `conditionally closed`.

## 16. Handoff notes

Read `docs/command-surface-exemptions.toml` first — it names, per entry, which milestone owns
the defect, and this milestone's entries are the ones to remove. Then run the census and keep
its JSON; the closure record's before/after comes from it, and a count typed from memory has
already been wrong twice in this workstream (45 vs 50 unserved, 8 vs 1 identities).

The nine deletions are cheap and the seventeen folds are not: a fold moves an effect-table key
and a TUI dispatch variant at the same time, and half a fold looks like a command that runs
and does nothing.
