# Command Surface Consolidation Milestone 005 — Catalog Exemptions

Status: ready for handoff
Repository baseline: `cf2edc632` (2026-11-29)

Source roadmap: `plans/subsystems/command-surface-consolidation-corrective-addendum.md` §7 M005, §5 (target architecture)

Long-term requirements:

- `plans/000-long-term-specification.md` — the command-catalog ownership clause.
- `plans/001-terminology-and-domain-model.md` — `### Command`.

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (accepted).
- `plans/adrs/ADR-0057-daemon-plugin-catalogue-ownership.md` (accepted).

Primary class: **capability + polish**.

## 1. Objective

No composer row exists outside the catalog. The six rows the guard cannot see enter the
catalog as frontend-effect commands, and the guard's own row source widens from one
`CommandAction` arm to all five, so a row added on any arm is measured the day it is added.

**Six, not seven.** The seventh, `/review`, is a `Dialog(Review)` row whose command id
`review` is already taken by `/review-change` (`command_catalog.rs:1913`). M003 §3 resolves it
by folding the dialog in as a form of that existing id, so it never needs an id of its own and
never enters as a seventh catalog command. This milestone's count and its stop condition S1
both change with that decision.

## 2. Why this milestone is ready

- The seven rows and their exact forms are derived, not listed by hand:
  `docs/command-surface-exemptions.toml` holds them with `defect = "out_of_guard"` and
  `owner_milestone = "M005"`.
- The defect is one filter, not a design question: the guard's ownership check parses built-in
  rows only (`scripts/check_command_catalog_ownership.py`, the row parser's own comment,
  'Parse only built-in rows for the catalog/registry ownership check'), while the census
  already enumerates the other arms.
- The catalog already has a kind for this: `CommandKind::FrontendEffect`, and
  `FrontendAction` is the declared finite set a frontend form must map to.

## 3. Current implementation evidence

`CommandAction` has **five** arms — `Dialog(Dialog)`, `Builtin(BuiltinSlashAction)`,
`Template`, `Process`, `Plugin`. The census finds three populated: 160 `Builtin`, 5 `Dialog`,
2 `Template`. The out-of-guard rows were seven; **six remain** in this milestone's scope:

| Row | Arm | What it does |
|---|---|---|
| `/models` | `Dialog(Model)` | opens the model picker |
| `/mcps` | `Dialog(Mcp)` | opens the MCP panel |
| `/files` | `Dialog(Files)` | opens the file panel |
| `/keybinds` | `Dialog(Keybind)` | opens the keybinding panel |
| ~~`/review`~~ | `Dialog(Review)` | **moved to M003** — folded into the existing `review` id as a form |
| `/pr` | `Template` | inserts the PR template into the composer |
| `/issue` | `Template` | inserts the issue template into the composer |

`Process` and `Plugin` have dispatch arms (`crates/codegg-tui/src/app/mod.rs`, the
`CommandAction::Process` and `CommandAction::Plugin` arms) and no registry row. That is the
same blind spot one step out: a row added on either arm would be invisible to a scan that
only reads `Builtin`, and the guard would report a clean tree.

## 4. Invariants that must not regress

- **I1 one catalog.** A recorded exemption set that the guard merely *checks* is a second
  list. The seven enter the catalog; they do not get a blessed side table.
- **I2 a frontend effect mutates nothing.** `FrontendActionDisposition` admits `NonMutating`
  and `ProcessLaunching`; opening a dialog is non-mutating, and `/pr`/`/issue` only write the
  composer draft.
- **I3 the guard fails closed.** An arm it cannot parse must be an error, not a skip — the
  current behaviour is a skip, which is the defect.
- **I4 no identity change.** The seven keep the names users type; only their ownership moves.

## 5. Scope

**In:** the seven rows; the guard's row source and its identity rule; the `FrontendAction`
mapping for the seven; the seven manifest entries.

**Out:** the popup's cap, ordering, wrap-around and level behaviour (hierarchy M002, M005).
Any change to what a dialog renders. The `/lsp`, `/terminal`, `/chat`, `/shell`, `/memory`
clusters (M003, M004).

## 6. Required production changes

**Catalog.** Seven descriptors with `kind: FrontendEffect`, a summary, and a form carrying the
same kind. `/review` enters only if M003 kept it: M003 merges the review surface and records
that `/review`'s catalog coverage is this milestone's, so read M003's closure record before
adding the id.

**Frontend actions (`crates/codegg-core/src/frontend_action.rs`).** Seven mappings, or fewer if
several rows share one action (five dialog opens are five openings but may be one action family;
decide once and record it). `check_frontend_action_set.py` requires every frontend form to map to
exactly one declared action and every action to serve at least one form, so the two lists land
together.

**Guard (`scripts/check_command_catalog_ownership.py`).** Widen the row parser to all five arms
and make an unrecognised arm a hard error. Then restate rule 1: it currently compares
`BuiltinSlashAction` variants to catalog identities, which cannot hold for a dialog row. The
rule becomes *every composer row has exactly one catalog identity*, keyed by the row's name —
and *every catalog identity has at least one composer row* stays as it is.

**Manifest.** Remove the seven `out_of_guard` entries. The defect class disappears from the
vocabulary if nothing needs it; keep the class only if a future arm genuinely cannot be covered,
and say why in the manifest header.

## 7. Ordered work packages

**WP1 — the guard first.** Intent: make the invisible visible before blessing anything. Widen
the parser, run it, and confirm it names the same seven the census does. Acceptance: with the
widened parser and the old rule, the guard fails on all seven — a guard that passes here has not
been widened.

**WP2 — the five dialogs.** Intent: five catalog identities, one form each, mapped to declared
non-mutating actions. Acceptance: each resolves and opens its panel; the action-set guard is
green.

**WP3 — the two templates.** Intent: two catalog identities whose action writes the composer
draft. Acceptance: each inserts its template; the action disposition is non-mutating.

**WP4 — `/review`.** Intent: catalog coverage for the Dialog row, conditional on M003's
outcome. Acceptance: one identity, one action, and the review panel still opens.

**WP5 — the identity rule.** Intent: restate rule 1 so it holds for every arm. Acceptance: the
guard passes on the widened set; an injected dialog row with no catalog identity fails it
(`--self-test`).

**WP6 — manifest and docs.** Acceptance: no `out_of_guard` entry remains; the census reports 0
out-of-guard rows.

## 8. Failure, cancellation, restart, and contention semantics

No runtime path changes. The seven are presentation verbs; opening a dialog, inserting a
template and loading a panel are synchronous UI actions with their own existing failure paths
(a panel that fails to load already toasts). The guard is the only new failure surface, and it
fails closed by design.

## 9. Compatibility and migration

No wire change: a `FrontendEffect` form is never sent to the daemon, and adding a catalog
identity for a name that already worked is not a rename. The catalog version bumps once with
M003/M004's edits or once here; two bumps in one release are harmless but should be one commit.

## 10. Required tests

- Each of the seven resolves to a catalog identity and its action opens what it opened before.
- Rule 1 in both directions over the widened row set.
- Guard self-test: a synthetic dialog row with no catalog identity is rejected; a catalog
  identity with no composer row is rejected (this direction already exists and must survive).
- The action set: seven forms, each mapping to exactly one action; no action left unmapped.

## 11. Required verification commands

```bash
python3 scripts/command_surface_census.py --json                  # out_of_guard must read 0
python3 scripts/check_command_catalog_ownership.py               # and --self-test
python3 scripts/check_frontend_action_set.py
cargo test -p codegg-core -- command_catalog
cargo test -p codegg-core -- frontend_action
cargo test -p codegg-tui -- completion
cargo fmt --all -- --check
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/command.md` — the five `CommandAction` arms, which are catalog-bearing, and the
frontend-effect rule. The addendum's §4.4 owner note and §12. The registry row.

## 13. Acceptance criteria

1. The census reports 0 `out_of_guard` rows.
2. All seven resolve, open or insert what they did before, and carry a declared action.
3. The guard's row parser covers five arms and errors on an unknown one.
4. Rule 1 holds in both directions over the widened set, proven by `--self-test`.
5. `scripts/verify.sh quick` exits 0.

## 14. Stop conditions

- **S1 — took effect.** M003 did not keep `/review` as an id of its own; it folded the dialog
  into the existing `review` id as a form (§1). So **six** rows enter, and this plan's count is
  corrected rather than the deletion reversed — exactly the branch written here.
- **S2.** A dialog row turns out to have a daemon effect behind it (opening it issues a
  request). Report it: it is a classification defect in M002's vocabulary, not a catalog gap.
- **S3.** Widening the parser makes the guard fail for a reason other than the seven. Stop and
  report the extra finding; do not widen the exemption list to absorb it.

## 15. Closure evidence required

`plans/closure/command-surface-consolidation-corrective/005-status.md`: the widened parser's
output before and after; the six rows with their actions; the rule-1 restatement with the
self-test output; census `out_of_guard: 0`; `verify.sh quick` labelled local. `conditionally
closed` without hosted CI.

## 16. Handoff notes

The instruction that looks easiest is the one to refuse: 'declare these seven as frontend-only
in a recorded set the guard checks'. That is a second list of what commands exist, kept in a
file, checked by a script — which is the arrangement ADR-0052 replaced. The catalog is the
list; the guard proves the other copies agree with it.

Widening the parser before adding the identities is deliberate: WP1 must fail, loudly, on all
seven. If it passes, the widening did not happen and the milestone has closed nothing.
