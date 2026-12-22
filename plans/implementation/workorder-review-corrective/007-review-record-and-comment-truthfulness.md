# Workorder Review Corrective Milestone R007 — Review-Record and Comment Truthfulness

Status: ready for handoff

Repository baseline: `bbd7fb55b`

Source roadmap:

- `plans/subsystems/workorder-review-corrective-addendum.md#milestone-r007--review-record-and-comment-truthfulness`

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/001-terminology-and-domain-model.md#17-review-checklist`
- `plans/002-long-term-roadmap.md#cross-phase-execution-rules`

Applicable ADRs:

- `plans/adrs/ADR-0103-daemon-owned-repositories-panel-organization.md` (read D5: archived session titles stay reserved; only a soft-deleted session frees its title). No new ADR.
- `plans/adrs/ADR-0106-unified-focus-scoped-keymap-and-vim-profile.md` (read the recorded TUI focus scopes; the record correction records desktop `editor.toml` consumption as deferred). No new ADR.

Primary class: polish

## 1. Objective

Make the review record and one doc comment match the behavior and delivery at `bbd7fb55b`: correct the repos-panel fork-title statement, the K003 stock-Helix capture count, and the Workorder 6 desktop `editor.toml` claim; record the Workorder 3 and Workorder 4 completion facts without rewriting their progress; and remove the dangling `App::situational_facts` reference.

## 2. Why this milestone is ready

The Workorder 9 Goal 1 audits confirmed every mismatch against source and the existing record files at `bbd7fb55b`. Each target document exists and is readable, the four factual corrections are known from code and receipts, and the comment reword changes no behavior. No production contract, test assertion, guard manifest, protocol, storage, or authority change is required.

## 3. Current implementation evidence

- `crates/codegg-core/src/session/store.rs` `allocate_fork_title` documents the candidate `<trimmed parent title> <n>` starting at `n = 1` and skipping any title used by a non-deleted session in the same project, "archived sessions included, ADR-0103 D5". The caller `SessionStore::fork_as` selects `title FROM session WHERE project_id = ? AND time_deleted IS NULL`, so archived sessions stay reserved and soft-deleted sessions are freed. `plans/closure/repos-panel/001-status.md` §2 "Additional plan requirements" says "archived titles may be reused" — the opposite of the code and of its own passing tests `fork_titles_increment_and_skip_archived_but_not_deleted_titles` and `concurrent_forks_of_one_parent_allocate_distinct_titles`.
- `plans/closure/tui-keymap-and-vim-parity/003-status.md` §1 and §4 (and the receipt audit matrix at `/Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/audit-matrix.md` header) state "8 stock Helix captures". The receipt `stock/` directory holds nine `helix-*.txt` files: `helix-ctrl-b.txt`, `helix-ctrl-f.txt`, `helix-increment-selection-a.txt`, `helix-increment-selection-x.txt`, `helix-increment-single.txt`, `helix-insert-home-end.txt`, `helix-insert-pagedown.txt`, `helix-normal-end.txt`, `helix-normal-home.txt` (plus `versions.txt` and `vim-probes.txt`). The 28 text/PNG capture and 48-row stock Vim counts are unaffected.
- `plans/closure/tui-keymap-and-vim-parity/001-status.md` §1 reports K001 complete and describes one Helix-format `editor.toml` feeding the shared `codegg-config::editor` parser and the TUI resolver/action catalog. `apps/desktop/src/keymap.ts` holds a renderer-local `localStorage` keymap and has no `parse_editor_config` or `editor.toml` reader. Workorder 6 Goal 1 spans the TUI, desktop and editor surfaces and says "the desktop is not a current priority, but the wiring needs to be in place"; the roadmap §3 already lists "Desktop widget binding adoption" as a non-goal. The closure must state the TUI-only delivery and record desktop `editor.toml` consumption as deferred, not claim a desktop consumer.
- `/Users/davidbowman/projects/screenshots/workorder3/work_order_3.md` (77 lines) and `/Users/davidbowman/projects/screenshots/workorder4/work_order_4.md` (105 lines) carry no Progress section, while both are `[DONE]` in `/Users/davidbowman/projects/screenshots/workorders_live/workorders_live.md` lines 42–43. Workorder 3's delivered outcomes live in `workorder3/audit/` and `audit-notes.md`, `plans/closure/sessionless-ide-surface-corrective/008-status.md`, and the closed maintainability roadmap (`plans/closure/maintainability-quality-corrective/001-status.md`–`006-status.md`); its Goal 8 literal target `/Users/davidbowman/projects/screenshots/work_order.md` was not updated. Workorder 4's goals 1–4 live in the closed `plans/subsystems/tui-contextual-space-and-workspace-files-roadmap.md` milestones M001–M004, their closures `plans/closure/tui-contextual-space-and-workspace-files/001-status.md`–`004-status.md`, and `workorder4/receipts/`; its Goal 5 push was not performed, because the workorder's own rules say "do not push" and the standing local-only rule applies.
- `crates/codegg-tui/src/app/turn_submit.rs` `TurnSubmitOutcome::reports_as_turn_failure` doc comment (line 102) cites "`App::situational_facts`'s documented precedence". `App::situational_facts` was removed by `c76aee70c`; only this comment retains the symbol in the crate. The current latch authority is `App::report_turn_error` and the explained behavior in `App::fail_contended_turn`: the row above the composer gives `last_error` absolute precedence over the live turn's status.

## 4. Invariants that must not regress

- Closure records and external workorder documents stay append-only: a correction is a new dated note; earlier rows, goals, progress entries and source-verification statements are not rewritten.
- Every corrected statement matches code or the receipt: archived titles remain reserved and soft-deleted titles are freed; the receipt has nine stock Helix captures; Workorder 6 delivery is TUI-only with desktop consumption deferred; Workorder 4 Goal 5 was not pushed.
- No production behavior, test, guard manifest, receipt capture, or existing assertion changes. No test is added for a record correction.
- The comment stays short, states what is true, and names no removed symbol, milestone, or planning record.
- A document is not re-stamped with a new `## Source verification` date unless it was actually re-read for the correction; a correction note carries its own date.
- The standalone local-only rule holds: no push, no CI, no merge.

## 5. Scope

### In scope

- `crates/codegg-tui/src/app/turn_submit.rs` doc comment on `reports_as_turn_failure`.
- `plans/closure/repos-panel/001-status.md` — dated correction for the fork-title statement.
- `plans/closure/tui-keymap-and-vim-parity/001-status.md` — dated correction for TUI-only delivery and deferred desktop `editor.toml` consumption.
- `plans/closure/tui-keymap-and-vim-parity/003-status.md` and the external receipt matrix `/Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/audit-matrix.md` — dated correction for nine stock Helix captures.
- `/Users/davidbowman/projects/screenshots/workorder3/work_order_3.md` and `/Users/davidbowman/projects/screenshots/workorder4/work_order_4.md` — dated Progress notes recording the completion facts.
- Focused checks and the quick gate.

### Explicitly out of scope

- Fixing any code defect from R001–R006 or any legacy `bugs.md` finding.
- Rewriting the erroneous historical lines in place or editing any `docs/validation/` closure record.
- A desktop `editor.toml` bridge or desktop keymap work.
- Re-dating or re-verifying unrelated sections of the touched records.
- Stale `architecture/tui.md` prose that names the removed `App::situational_facts` or the removed composer hint row; that is a wider architecture-doc correction, not this milestone's deliverable boundary. Record it in the R007 closure's residual notes if it remains.

## 6. Required production changes

### Core/domain

- None.

### Storage and migrations

- None.

### Protocol and DTOs

- None.

### Runtime and concurrency

- None.

### Frontend or operator surface

- In `crates/codegg-tui/src/app/turn_submit.rs`, reword the `reports_as_turn_failure` doc comment so it states the precedence directly (the row above the composer gives `last_error` absolute precedence over the live turn's status, so latching would replace it with a stale `✗` line) without citing `App::situational_facts`. Keep the contention exclusion, the toast behavior, and the `/logs` retention sentence. Do not change the function or its tests.

### Security and authorization

- None. No secret, credential, or new filesystem access is introduced.

### Documentation and static guards

- **Repos-panel closure (`plans/closure/repos-panel/001-status.md`):** append a dated correction section after the existing content stating that `allocate_fork_title` skips every non-deleted title in the project (`time_deleted IS NULL`), which includes archived sessions per ADR-0103 D5, while a soft-deleted session's title is freed; the earlier "archived titles may be reused" statement is wrong. Cite `allocate_fork_title`, `SessionStore::fork_as`, and the existing fork-title tests. Do not rewrite the requirement row.
- **K001 closure (`plans/closure/tui-keymap-and-vim-parity/001-status.md`):** append a dated correction stating that the delivered `editor.toml` work is TUI-only — the shared `codegg-config` parser plus the TUI global/editor/composer/panel scopes — and that the desktop does not consume `editor.toml` at this baseline; desktop consumption is deferred. Name `apps/desktop/src/keymap.ts` as the current desktop-local keymap and do not claim a desktop consumer.
- **K003 closure (`plans/closure/tui-keymap-and-vim-parity/003-status.md`):** append a dated correction naming the nine stock Helix captures and stating the earlier count of eight is off by one; keep the 28 text/PNG and 48-row Vim counts unchanged.
- **K003 audit matrix (`/Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/audit-matrix.md`):** append a dated note after the existing content correcting "8 stock Helix tui-test captures" to nine and naming the nine files; do not modify or delete any capture.
- **Workorder 3 record (`/Users/davidbowman/projects/screenshots/workorder3/work_order_3.md`):** append a dated Progress note recording that the document had no Progress section, the delivered closures/receipts that carry its goals, and that Goal 8's literal target `/Users/davidbowman/projects/screenshots/work_order.md` was not updated (status is recorded in `workorders_live.md` line 42). Do not rewrite a goal.
- **Workorder 4 record (`/Users/davidbowman/projects/screenshots/workorder4/work_order_4.md`):** append a dated Progress note recording the M001–M004 closures and receipts, and that Goal 5's push was not performed because the workorder's rule block says "do not push" and the standing local-only rule applies (status is recorded in `workorders_live.md` line 43). Do not rewrite a goal.
- No new guard or manifest edit. No doc gets a fresh `## Source verification` date unless its content was re-read for the correction.

## 7. Ordered work packages

### Work package A — Remove the dangling comment reference

Intent:

The `reports_as_turn_failure` doc comment explains the contention exclusion without naming a removed symbol.

Required changes:

- Reword the doc comment in `crates/codegg-tui/src/app/turn_submit.rs` to name `last_error`'s precedence over the live turn's status rather than `App::situational_facts`.
- Run `cargo test -p codegg-tui --lib -- app::turn_submit` and confirm the comment no longer matches `situational_facts`.

Acceptance evidence:

- The focused turn-submit tests pass unchanged; the crate source contains no `situational_facts` reference in `turn_submit.rs`; the comment stays within the comment budget.

### Work package B — Correct the in-repo closure records

Intent:

The repos-panel and keymap closure records state what the code and receipts actually show.

Required changes:

- Append the dated fork-title correction to `plans/closure/repos-panel/001-status.md`.
- Append the dated TUI-only/desktop-deferred correction to `plans/closure/tui-keymap-and-vim-parity/001-status.md`.
- Append the dated nine-capture correction to `plans/closure/tui-keymap-and-vim-parity/003-status.md`.
- Append the same nine-capture note to the external receipt `audit-matrix.md`.
- Confirm against `crates/codegg-core/src/session/store.rs` `allocate_fork_title`/`fork_as`, `apps/desktop/src/keymap.ts`, and `ls stock/helix-*.txt` before writing each note; quote only what was checked.

Acceptance evidence:

- The appended notes exist and are dated; the original record lines are untouched; `git diff` for the three closure files shows additions only; `git diff --check` passes.

### Work package C — Add the external Workorder 3 and 4 completion notes

Intent:

The external workorder documents gain the progress record they lack, without rewriting their goals.

Required changes:

- Append the dated Progress note to `work_order_3.md` with the audited closures/receipts and the literal-target fact.
- Append the dated Progress note to `work_order_4.md` with the M001–M004 closures/receipts and the unpushed Goal 5 fact.
- Re-read both files first; if either already has a Progress section or an unexpected edit, append under it or stop and report rather than overwrite.

Acceptance evidence:

- Both files contain one dated Progress note; the goal text and rule blocks are byte-identical to the pre-edit files; the notes name the exact closure paths and the `workorders_live.md` lines.

## 8. Failure, cancellation, restart, and contention semantics

- No runtime behavior changes. A failed edit must leave no partial record; edit each document in one write and re-read after writing.
- The external records are outside Git: re-read before appending and use `git diff --check` only for the repository files. If a target document is missing or opened by another writer, stop and report rather than creating or replacing it.
- No cancellation, restart, or contention path exists for a record-only change.

## 9. Compatibility and migration

No wire, storage, API, or configuration change. The corrections are additive notes under dated headings, or one comment reword. Earlier closure assertions stay in place as history; no migration or rename occurs.

## 10. Required tests

### Focused unit tests

- Existing `app::turn_submit` tests, including `contention_is_not_a_latched_turn_failure`, pass unchanged.

### Integration tests

- None new. The Quick gate runs the existing guard set.

### Restart and recovery tests

- Re-read each changed document after writing and confirm the appended text is present and the prior content is intact.

### Contention and cancellation tests

- None; record-only change.

### Security and negative tests

- No secret or credential appears in any note. `grep -n "situational_facts" crates/codegg-tui/src/app/turn_submit.rs` returns no match.

### Migration and compatibility tests

- No storage or catalog change. `scripts/verify.sh quick` passes.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib -- app::turn_submit
python3 scripts/check_comment_budget.py
python3 scripts/check_doc_budget.py
git diff --check
scripts/verify.sh quick
```

Use the actual module/filter names present at implementation time; do not claim a command that was not run. The record checks are read-back commands: `grep -n "situational_facts" crates/codegg-tui/src/app/turn_submit.rs`, `ls /Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/stock/helix-*.txt | wc -l`, and re-reading the appended notes.

## 12. Documentation updates

- The three in-repo closure records and the external K003 audit matrix receive dated correction notes as specified in §6.
- The external Workorder 3 and 4 documents receive dated Progress notes.
- No other doc is re-stamped. `architecture/tui.md` references to the removed `situational_facts` and composer hint row are recorded as residual notes in the R007 closure if still present, not silently edited.

## 13. Acceptance criteria

- `crates/codegg-tui/src/app/turn_submit.rs` no longer references `App::situational_facts` and its turn-submit tests pass.
- `plans/closure/repos-panel/001-status.md` states archived titles remain reserved and soft-deleted titles are freed.
- `plans/closure/tui-keymap-and-vim-parity/003-status.md` and the K003 audit matrix state nine stock Helix captures.
- `plans/closure/tui-keymap-and-vim-parity/001-status.md` states TUI-only delivery and desktop `editor.toml` consumption deferred.
- `work_order_3.md` and `work_order_4.md` each carry a dated Progress note recording the audited closures/receipts and their literal completion facts (untouched master target; unpushed Goal 5), with their goals unchanged.
- No production code, test, guard, receipt capture, or historical record line is rewritten; `git diff --check` and `scripts/verify.sh quick` pass.

## 14. Stop conditions

- The code or receipts contradict a correction (for example, an archived title is freed, or the stock directory has a different count); stop and report the actual evidence instead of writing the note.
- A record file is missing, unreadable, or differs from the audited content; stop and report rather than creating it or rewriting history.
- Removing the comment's parenthetical would change an invariant or require editing a test; stop and report.
- A guard fails on the appended notes (for example, doc or comment budget); use only the sanctioned banking path if applicable, otherwise stop and report.
- The wider `architecture/tui.md` stale prose would require a large rewrite; record it as residual rather than expanding the milestone.

## 15. Closure evidence required

Record the exact comment reword, each appended dated note with its file path, the read-back checks (symbol grep, nine-file list, untouched goal lines), the focused test result, and `scripts/verify.sh quick`. State the residual `architecture/tui.md` reference if not corrected.

## 16. Handoff notes

- Append, never rewrite: the closure records and external workorders are historical provenance. Put each correction under a new dated heading at the end of the file.
- Re-check each target immediately before editing: `allocate_fork_title` and `fork_as` in `crates/codegg-core/src/session/store.rs`, `apps/desktop/src/keymap.ts`, the nine `stock/helix-*.txt` files, and `workorders_live.md` lines 42–43.
- `App::situational_facts` was removed by `c76aee70c`; the remaining latch authority is `App::report_turn_error` and the explanatory wording in `App::fail_contended_turn`. Cite neither a removed symbol nor a planning record in the comment.
- The Workorder 4 Goal 5 push conflicts with that workorder's own "do not push" rule and the standing local-only rule; record the conflict, do not push.
- Use the local date 2026-12-22 for the correction notes; no push, no CI, no merge.

## Source verification

2026-12-22 — re-read `allocate_fork_title`, `SessionStore::fork_as` (`time_deleted IS NULL`), `plans/closure/repos-panel/001-status.md:53`, `plans/closure/tui-keymap-and-vim-parity/001-status.md:28`, `plans/closure/tui-keymap-and-vim-parity/003-status.md:41,129`, the K003 receipt `stock/` listing (nine `helix-*.txt` files), `apps/desktop/src/keymap.ts`, `crates/codegg-tui/src/app/turn_submit.rs:98-104`, `App::fail_contended_turn`, `c76aee70c` (removal of `App::situational_facts`), and the Workorder 3/4 records at `bbd7fb55b` and in `/Users/davidbowman/projects/screenshots/`. No Cargo, build, test, or formatting command was run during planning.
