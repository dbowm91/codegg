# Workorder Review Corrective Milestone 007 — Closure Status

Status: **closed** (2026-12-22)

Source implementation plan:

- `plans/implementation/workorder-review-corrective/007-review-record-and-comment-truthfulness.md`

Source subsystem roadmap:

- `plans/subsystems/workorder-review-corrective-addendum.md#12-milestone-status`

Repository baseline reviewed: `f0e063c8a` (HEAD; worktree carries the Workorder 9 Goal 2 changes).

Implementation commits or pull requests:

- Local Workorder 9 Goal 2 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

R007 is complete. The dangling `App::situational_facts` reference in `crates/codegg-tui/src/app/turn_submit.rs` is reworded without a removed-symbol citation. Dated correction notes now state that repos-panel fork titles keep archived titles reserved and free soft-deleted ones, that K003 holds nine stock Helix captures rather than eight, and that K001 delivered `editor.toml` for the TUI only with desktop consumption deferred. Dated Progress notes in the external Workorder 3 and Workorder 4 records record the audited closures and receipts without rewriting their historical text; neither goal text was changed. `cargo test -p codegg-tui --lib -- app::turn_submit` (23 passed), `git diff --check` and `scripts/verify.sh quick` (151 guards, 0 failed) pass. The stale `architecture/tui.md` prose that still names `App::situational_facts` is recorded below as a residual, as the plan permits.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| `turn_submit.rs` no longer references `App::situational_facts`; turn-submit tests pass | `crates/codegg-tui/src/app/turn_submit.rs` reworded `reports_as_turn_failure` docs; `grep -n situational_facts` returns no match in the file; `cargo test -p codegg-tui --lib -- app::turn_submit` | pass | 23 passed; the comment still explains `last_error` precedence without the removed symbol |
| Repos-panel closure no longer claims archived titles may be reused | `plans/closure/repos-panel/001-status.md` appended `Record correction — 2026-12-22` | pass | States `fork_as` selects `time_deleted IS NULL`; archived titles stay reserved; the existing tests assert it |
| K003 closure and audit matrix state nine stock Helix captures | `plans/closure/tui-keymap-and-vim-parity/003-status.md` appended correction; K003 audit matrix at `/Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/audit-matrix.md` appended correction | pass | `stock/` holds nine `helix-*.txt` files; the 28 text/PNG captures and 48-row Vim probe are unchanged |
| K001 closure states TUI-only delivery and desktop `editor.toml` consumption deferred | `plans/closure/tui-keymap-and-vim-parity/001-status.md` appended correction | pass | Desktop `apps/desktop/src/keymap.ts` holds a renderer-local `localStorage` keymap with no `editor.toml` reader |
| Workorder 3 and Workorder 4 records carry dated Progress notes without changing goals | `/Users/davidbowman/projects/screenshots/workorder3/work_order_3.md` and `/Users/davidbowman/projects/screenshots/workorder4/work_order_4.md` appended Progress notes | pass | Workorder 3 records the untouched literal master target; Workorder 4 records the local-only commit and no push |
| Comment/doc budget and quick pass | §4 | pass | `check_comment_budget.py`, `check_doc_budget.py` and quick pass; no comment budget banking |

## 3. Production implementation evidence

- `crates/codegg-tui/src/app/turn_submit.rs`: the `reports_as_turn_failure` comment now says the row above the composer gives `last_error` precedence over live status and that the refusal is reported as a toast; the removed `App::situational_facts` symbol is no longer cited.
- `plans/closure/repos-panel/001-status.md`: appended dated correction; `allocate_fork_title` and `SessionStore::fork_as` select `time_deleted IS NULL`, so archived sessions keep their titles and soft-deleted sessions free theirs.
- `plans/closure/tui-keymap-and-vim-parity/001-status.md`: appended dated correction; the delivered `editor.toml` work is TUI-only and desktop consumption is deferred.
- `plans/closure/tui-keymap-and-vim-parity/003-status.md` and `/Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/audit-matrix.md`: appended dated correction; the stock receipt has nine `helix-*.txt` captures, not eight.
- `/Users/davidbowman/projects/screenshots/workorder3/work_order_3.md`: appended dated Progress note naming the audit closures, receipts and the untouched literal master target; the goal text is unchanged.
- `/Users/davidbowman/projects/screenshots/workorder4/work_order_4.md`: appended dated Progress note naming the closed milestones, receipts and the local-only/no-push conflict; the goal text is unchanged.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-tui --lib -- app::turn_submit
grep -n situational_facts crates/codegg-tui/src/app/turn_submit.rs
python3 scripts/check_comment_budget.py
python3 scripts/check_doc_budget.py
git diff --check
scripts/verify.sh quick
```

### Results

- `app::turn_submit`: 23 passed.
- `grep -n situational_facts crates/codegg-tui/src/app/turn_submit.rs`: no matches (exit 1).
- `check_comment_budget.py`: pass.
- `check_doc_budget.py`: pass.
- `git diff --check`: pass.
- `scripts/verify.sh quick`: 151 guards passed, 0 failed.
- Read-back checks: the three in-repo closure records and the external audit matrix carry the dated correction notes; the stock directory contains nine `helix-*.txt` files; the Workorder 3 and Workorder 4 goal lines are unchanged.

## 5. Invariant review

- Historical records are append-only: each correction is a dated note at the end; no earlier line, goal, closure status or receipt was rewritten.
- The records now agree with source and receipts: archived titles stay reserved, nine stock Helix captures exist, and the `editor.toml` consumer is TUI-only.
- The comment reword leaves failure-latch behavior unchanged; `TurnSubmitOutcome::reports_as_turn_failure` still matches `Rejected`, `TransportFailure` and `Unexpected`.

## 6. Failure and recovery review

No runtime behavior changed. The record and comment edits do not affect recovery paths; turn-submit tests pass. A later record correction remains append-only and must cite the same source or receipt evidence.

## 7. Migration and compatibility review

No production code, protocol, storage, config, keymap, test assertion, guard manifest or historical record line changed. The only production file edit is a doc comment; the rest are record corrections. No migration or compatibility impact.

## 8. Security review

No authority, filesystem read, network path, logging or secret handling changed. The comment rewrite removes a stale symbol reference and retains the existing explanation of latched error precedence.

## 9. Documentation and operations

Appended dated corrections to `plans/closure/repos-panel/001-status.md`, `plans/closure/tui-keymap-and-vim-parity/001-status.md`, `plans/closure/tui-keymap-and-vim-parity/003-status.md`, the K003 audit matrix, and the external Workorder 3/4 records. No other doc was re-stamped.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | `architecture/tui.md` still names the removed `App::situational_facts` at lines 804 and 10450 and describes the former composer situational row. | The historical architecture prose is stale; the code and the R007 comment no longer reference `situational_facts`. | Recorded residual per §12; a later documentation pass should remove or rewrite the stale prose. |

## 11. Roadmap disposition

Milestone R007 closed. R001–R006 are independent and closed in the same local Workorder 9 Goal 2 pass.

## 12. Registry updates

Updated the roadmap status table and `plans/registry.md` row to closed with this record; Workorder 9 progress recorded locally. No push was performed.

## Source verification

**2026-12-22** — re-read `reports_as_turn_failure`, `allocate_fork_title`, `fork_as` (`time_deleted IS NULL`), the repos-panel and K001/K003 closure tails, the K003 audit matrix tail, the Workorder 3/4 appended notes and the nine `helix-*.txt` stock captures; ran the commands above and `scripts/verify.sh quick` on the worktree at baseline `f0e063c8a` with the Goal 2 changes uncommitted.
