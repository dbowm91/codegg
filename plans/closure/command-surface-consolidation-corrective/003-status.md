# Command Surface Consolidation M003 — Closure Status

Status: **conditionally closed**. Production is complete and locally verified; the missing
evidence is hosted CI, which has never run for this worktree, and that single condition is
named in §10.

Source implementation plan:
`plans/implementation/command-surface-consolidation-corrective/003-diagnostics-clusters.md`

Source roadmap: `plans/subsystems/command-surface-consolidation-corrective-addendum.md` §7 M003.

Repository baseline reviewed: `27340a6ba`, the last commit before the milestone's first work
package. Implementation commits: `4f1d3b373` (WP1, the nine deletions), `43c65ed61` and
`b2519457a` (its format and comment-budget follow-ups), `f7c5a3f80` (WP2/WP3, the
seventeen-form fold), `2e26f10d0` (WP4/WP5, the review merge and the duplicate row),
`c53a6dd61` (a pre-existing red test and two dead functions found on the way), and the WP6
documentation change that carries this record.

## 1. Executive finding

The milestone asked for three families to stop presenting one operation per spelling. It
delivered two folds and one deletion:

- the `/lsp` family is **one** catalog id with seventeen forms, after the nine ids that could
  not execute in the shipped configuration were deleted first (delete-then-fold, in that
  order, because folding an id that cannot run would preserve the defect inside a form);
- the review surface is **three workflows under four names** — `/review-change` carrying
  `<preview-id>`, `patch` and `files`; `/security-review` carrying its start form plus `show`
  and `cancel`; `/lsp review-file` — where eight names stood before;
- the second `/stats` row is gone, because `/tui-stats` was already the catalog's declared
  alias of `/stats`, so the duplicate was the **row**, not the spelling.

Two rows that the census classified `out_of_guard` — `/diff` and `/review` — are now forms of
catalog-owned ids, so they are inside the guard for the first time. The catalog version moved
6 → 8 (one bump per fold) so a pinned frontend is refused rather than silently spelling an id
that no longer resolves.

## 2. Census before and after

Every figure below is `python3 scripts/command_surface_census.py --json`; none is typed from
memory. "Before" is M002's closing measurement, which is the baseline this milestone
inherited.

| Measure | Before | After |
|---|---|---|
| Catalog identities (`command_id`) | 159 | **131** |
| Catalog forms | 165 | **157** |
| ... `DaemonEffect` forms | 109 | **100** |
| ... `FrontendEffect` forms | 56 | **57** |
| TUI composer rows | 167 | **137** |
| `BuiltinSlashAction` variants | 159 | **131** |
| Daemon effect-table rows | 81 | **81** (triples re-keyed in place) |
| Effect-table identities | 64 | **61** |
| Duplicate identities | 1 | **0** |
| Unexecutable rows | 9 | **0** |
| Declared-daemon forms with no effect row | 28 | **19** |
| Rows outside the catalog guard | 7 | **6** |
| Acknowledged stubs | 2 | 2 (`/fork`, `/variants`; M004's) |
| Catalog version | 6 | **8** |

By cluster, the only one this milestone owns:

| `/lsp` cluster | Rows | Served | Declared daemon but unserved | Unexecutable |
|---|---|---|---|---|
| Before | 26 | 17 | 9 | 9 |
| After | **1 id, 17 forms** | **17** | **0** | **0** |

## 3. Production implementation evidence

### 3.1 `/lsp` — seventeen forms of one identity

The form is resolved from the catalog's declared paths (`command_route::split_form`), so an
undeclared spelling reaches no handler. Every form below has a `build_inner_request` arm and
an `EFFECT_TABLE` triple, which `the_effect_table_is_closed` proves as a closed set rather
than by sample.

| Form | Argument | Kind | Effect key in `build_inner_request` |
|---|---|---|---|
| `status` | — | `DaemonEffect` | `("lsp","status")` |
| `servers` | — | `DaemonEffect` | `("lsp","servers")` |
| `capabilities` | `<server-key>` | `DaemonEffect` | `("lsp","capabilities")` |
| `errors` | `<server-key>` | `DaemonEffect` | `("lsp","errors")` |
| `root` | `<path>` | `DaemonEffect` | `("lsp","root")` |
| `restart` | `<server-key>` | `DaemonEffect` | `("lsp","restart")` |
| `stop` | `<server-key>` | `DaemonEffect` | `("lsp","stop")` |
| `cache-status` | — | `DaemonEffect` | `("lsp","cache-status")` |
| `cache-clear` | — | `DaemonEffect` | `("lsp","cache-clear")` |
| `context-diagnostics` | — | `DaemonEffect` | `("lsp","context-diagnostics")` |
| `repair-local` | `<path[:line]>` | `DaemonEffect` | `("lsp","repair-local")` |
| `review-file` | `<path>` | `DaemonEffect` | `("lsp","review-file")` |
| `impact` | `<path:line:col>` | `DaemonEffect` | `("lsp","impact")` |
| `test-repair` | `<test-file> [failure-text]` | `DaemonEffect` | `("lsp","test-repair")` |
| `interface` | `<path[:symbol]>` | `DaemonEffect` | `("lsp","interface")` |
| `cross-repair` | `<primary> [related...]` | `DaemonEffect` | `("lsp","cross-repair")` |
| `call-neighbors` | `<path:line:col> [incoming\|outgoing\|both]` | `DaemonEffect` | `("lsp","call-neighbors")` |

The last seven are decision D1's agent workflows; D1 was adopted as **fold**, so they are
forms 11–17 rather than deletions, and `the_lsp_operations_are_seventeen_forms_of_one_identity`
asserts the count, the single identity and that each form carries its own summary.

### 3.2 The review surface — three workflows, four names

| Workflow | Command | Handler | Evidence |
|---|---|---|---|
| A pending agent change | `/review-change <preview-id>` | `change_review::open_via_daemon` — the daemon owns the preview store (M007-H, D4) | the pre-existing change-review tests |
| The working-tree patch | `/review-change patch [path]` | `diff::dispatch_diff` → `daemon_git`'s read | `crate::core_daemon m007i_daemon_diff` (3 tests), which now requests `("review","patch")` |
| The changed-file panel | `/review-change files` | `FrontendAction::OpenReviewDialog` → `App::open_dialog(Dialog::Review)` | `check_frontend_action_set.py` (declared, dispatched, non-mutating) |
| The security review | `/security-review` | `security::dispatch_security_review` | `crate::security_permission` (55 tests) |
| Its result panel | `/security-review show` | `dispatch_security_review_show` | `the_show_and_cancel_forms_belong_to_the_one_security_review_row`, `security_review_show_with_receipt_opens_dialog` |
| Cancellation | `/security-review cancel` | `dispatch_security_review_cancel` | the same family |
| A single file's semantic review | `/lsp review-file <path>` | the `lsp` form table above | `command_catalog` + `daemon_commands` |

A mixed-kind id is sanctioned by the catalog itself: a descriptor carries the kind of its
**default** form and each form carries its own (`command_catalog.rs:171`), which is why
`review` can stay `DaemonEffect` while carrying a `FrontendEffect` `files` form. The plan's
fallback (a distinct id, recorded as a deviation) was therefore not needed and is not used.

### 3.3 The duplicate

`/tui-stats` is an **alias** in the catalog and was a second registry row with its own
description. The row was deleted and `.with_aliases(&["/tui-stats"])` sits on `/stats`, so
both spellings resolve and the completion list offers the identity once —
`the_stats_alias_and_name_resolve_to_one_row`.

### 3.4 What the folds re-keyed

`("diff","")` → `("review","patch")`; `("security_review_show","")` and
`("security_review_cancel","")` → `("security_review","show")` and
`("security_review","cancel")`. The effect table is unchanged at 81 rows because each
re-key replaces a row rather than adding one. The frontend's own caller
(`commands/diff.rs`) now sends the form it actually means.

## 4. Verification executed

Local only. **No hosted CI run exists for this worktree** — the condition in §10.

| Command | Result |
|---|---|
| `scripts/verify.sh quick` at `2e26f10d0` | **passed** (the integration gate) |
| `scripts/verify.sh quick` on the WP6 tree | **passed** |
| `cargo test -p codegg-tui --lib` | 3335 passed, 1 ignored |
| `cargo test -p codegg-core --lib` | 1067 passed |
| `cargo test -p codegg --lib daemon_commands` | 23 passed |
| `cargo test -p codegg --test core_daemon -- command_catalog_m007d` | 12 passed |
| `cargo test -p codegg-tui --test security_permission` | 55 passed |
| `cargo test -p codegg-tui --test core_daemon -- m007i_daemon_diff` | 3 passed |
| `cargo test -p codegg-tui --test tui_render -- <four affected families>` | 24 / 11 / 4 / 70 passed |
| `python3 scripts/command_surface_census.py --json` | the figures in §2 |
| `python3 scripts/check_command_catalog_ownership.py` | clean |
| `python3 scripts/check_command_catalog_ownership.py --self-test` | 15 injected defect classes rejected |
| `python3 scripts/check_frontend_action_set.py` | clean |
| `python3 scripts/check_comment_budget.py` | passed (re-banked twice, see §10) |
| `python3 scripts/check_test_duplication.py`, `check_test_assertion_quality.py` | passed |

## 5. Invariant review

- **One identity per command.** `/lsp` is one id over seventeen forms; the review surface is
  four names over three workflows; `/stats` is one row with two spellings. No retired spelling
  resolves, which the plan requires and `a_retired_spelling_resolves_to_nothing` asserts.
- **Form resolution is catalog-driven, not positional.** `split_form` takes the longest
  *declared* form path that prefixes the argument, so an undeclared word cannot reach a
  handler — `/review-change thing` is still read as a preview id, which is what it named
  before the fold.
- **A kind is a claim and the route is the evidence.** Every folded daemon form has both an
  effect-table triple and a `serves_form` answer; every frontend form names a declared action
  the app dispatches. The `files` form is the only frontend form this milestone added, and
  `check_frontend_action_set.py` proves the declaration is dispatched and non-mutating.
- **The catalog version guards a pinned frontend.** 6 → 8; a `CommandExecute` carrying either
  old version is a typed refusal.

## 6. Failure and recovery review

No runtime path changed shape: a fold re-keys a request the daemon already built. The two
handlers that gained a form resolver fall through rather than erroring — an empty tail prints
the form list (`/review-change`) or starts the workflow (`/security-review`) — so a user who
types the old bare spelling gets a bounded instruction rather than a silent no-op.

## 7. Migration and compatibility review

There is no migration: the catalog is compiled in, not stored. Compatibility is deliberately
broken once, by the version bump: a frontend pinned at catalog version 6 or 7 is refused
instead of executing the wrong form. No legacy spelling was added and none resolves.

## 8. Security review

The fold's security question is the observer allowlist, because it is a **fail-closed name
list** and two of the folded ids mix reads with mutations. It now reads the *form* for every
folded id:

- `review-change` / `preview-review` admit `patch` and `files` — exactly the two ids the
  pre-fold list named (`diff` and the `Dialog::Review` row) — and keep the `<preview-id>`
  default **blocked**, because `/review-change` was never on the list;
- `security-review` admits `show` only, which is exactly the retired `/security-review-show`,
  and keeps the start and cancel forms blocked;
- `diff`, `review` and `security-review-show` leave the list because they no longer resolve;
- `tui-stats` stays, because it still resolves as an alias of `/stats`.

Without the form gate a name-only list would have had to allow the id and thereby grant a
mutation, or block it and lose a read. `check_observer_block` hands the whole input to the
gate for the same reason, and the read-only policy test asserts both directions.

## 9. Documentation and operations

- `architecture/command.md`: the two `/lsp-*` table rows became one `/lsp` row listing its
  seventeen forms; the four review rows became two; every guarded count moved with them
  (137 cached rows, 131 catalog ids, 157 forms, 100/57 by kind, 131 variants); a dated
  re-verification entry records the measurement and marks the earlier entries as history
  rather than live claims.
- The addendum's §4.1/§4.3/§4.4 now record what landed, §12's status table moves M003, and
  `plans/registry.md` carries the dated update.
- The source comments that named retired spellings were repointed in the same change, so no
  `///` in `src/` or `crates/*/src/` teaches a command that does not resolve.

## 10. Unresolved findings

| Severity | Finding |
|---|---|
| medium | **Hosted CI has never run for this worktree.** Every figure in §4 is local. The milestone is `conditionally closed` on exactly this: the record becomes `closed` when a hosted run of the same tree is observed. |
| low | The `architecture/command.md` provenance log still contains older paragraphs with figures that were already stale before M003 (159 commands / 167 forms / 126 daemon / 41 frontend). They are marked as dated history rather than rewritten, which is this file's own convention; the live claims above them are corrected. |
| low | `change_review`'s apply path is untouched by this milestone. Folding `patch` and `files` under it means the apply path now shares an id with two reads, so a future change that widens that id must widen the observer gate's form list deliberately — it is asserted, not inferred. |

## 11. Roadmap disposition

M003 is `conditionally closed`. The delete-then-fold order it established is the template for
M004: an id that cannot execute is deleted before its family is folded, so no fold can carry
a defect forward inside a form.

## 12. Registry updates

- `plans/registry.md`: the workstream row moves to "M003 conditionally closed" and carries a
  dated update; its blocker cell now points at this record.
- `plans/subsystems/command-surface-consolidation-corrective-addendum.md` §12: M003 `closing`
  → `conditionally closed`, closure record linked.
- **Unblock audit: nothing became newly `ready`.** M004's hard dependencies are M002 and M003;
  M003 is discharged here, but M002 remains `blocked` on the `chat_send` and `start_turn`
  forms, so M004 stays blocked. M005 depends on M003 **and** M004, so it stays blocked on
  M004. M007 is independent and was already `ready`.