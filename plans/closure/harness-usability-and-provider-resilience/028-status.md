# Harness Usability and Provider Resilience Milestone 028 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/028-apply-patch-edit-and-directory-diagnostics.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`. Repository baseline reviewed: `fb9b29a60`. Implementation commit: `2641db10c` (M024–M032). Live acceptance: WP C iteration 5 receipt `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-5/` at clean `2641db10c`; iteration 5 ended on a terminal provider `stream_interrupted` error after 260 ledger rows and wrote no `agentfindings.md`, so focused tests and observed run artifacts are the evidence source.

## 1. Executive finding

Milestone 028 is closed. `apply_patch mode=create` now refuses a unified diff with an accurate message ("mode=create expects raw file contents; you supplied a unified diff ... use mode=update"); `edit` rejects an empty `old_string` before reading the path; and `write`, `apply_patch` (create, overwrite, update, delete, move) reject a directory target with an actionable "path is a directory ... choose a file path" error and the correct writer-fence outcome. Focused tests passed for `apply_patch` (16), `edit` (10) and `write` (14).

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Clear `mode=create` diff refusal | `src/tool/apply_patch.rs::apply_create` message; `create_mode_rejects_diff_and_creates_nothing` updated | pass | Focused tests |
| Empty `old_string` rejected before path read | `src/tool/edit.rs` guard before path resolution; `empty_old_string_refuses_before_reading_the_path` | pass | Focused tests |
| Directory targets are actionable | `directory_target_error` / `is_directory_target_error` in `src/tool/util.rs`; `write` and all `apply_patch` modes check `is_dir` and `IsADirectory`; tests assert the error and untouched directory | pass | Focused tests |
| Writer-fence outcome correct | Directory refusals use `WriterFenceOutcome::NoEffect` | pass | Focused tests |

## 3. Production implementation evidence

- `src/tool/util.rs`: added `is_directory_target_error` and `directory_target_error`.
- `src/tool/apply_patch.rs`: updated the `mode=create` diff-refusal wording; added directory checks in create, overwrite, update, delete and move paths with `IsADirectory` mapping.
- `src/tool/edit.rs`: empty `old_string` refusal before path resolution; `try_edit` also refuses empty input.
- `src/tool/write.rs`: directory check and `IsADirectory` mapping with actionable error.
- Tests added: `directory_targets_get_actionable_errors_and_stay_untouched`, `empty_old_string_refuses_before_reading_the_path`, `directory_target_is_refused_with_an_actionable_error`.

## 4. Verification executed

```bash
cargo test -p codegg --lib tool::apply_patch   # 16 passed
cargo test -p codegg --lib tool::edit         # 10 passed
cargo test -p codegg --lib tool::write        # 14 passed
scripts/verify.sh quick                       # passed
```

Iteration-5 logs contain unrelated `apply_patch` and `edit` probe errors (move header and ambiguous match), not these diagnoses; the new paths are covered by focused tests.

## 5. Invariant review

- `mode=create` still refuses to clobber an existing file; update/delete still require an existing file; permission checks are unchanged.
- No source mutation happens before a directory or empty-input refusal (`NoEffect`).

## 6. Failure and recovery review

A directory check precedes the write/read/remove in each mode, and `IsADirectory` from the OS is mapped to the same actionable error so a TOCTOU race still reports clearly and does not report an unproven write. Empty `old_string` fails before any path read.

## 7. Migration and compatibility review

No schema or wire change; error text changes only. Existing callers that supplied an empty `old_string` must use `write` or `apply_patch`; this was the intended correction.

## 8. Security review

Refusals are typed without echoing file contents; the directory helper includes only the validated path; no authority changes.

## 9. Documentation and operations

- `architecture/tool.md` carries a dated 2026-12-17 verification note naming `directory_target_error`, the empty-`old_string` refusal and the updated `mode=create` wording.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| Cross-milestone deferred iteration-4 P2/P3 findings (e.g. double error prefixes, `write` visible directory creation) | low | Listed in `009-status.md` §10; M028 covers directory targets and the empty edit only |

## 11. Roadmap disposition

Milestone 028 is closed and the roadmap row is marked closed. Plan 009 closes with a documented 5-iteration stop in `plans/closure/harness-usability-and-provider-resilience/009-status.md`; deferred iteration-4 P2/P3 items are listed there in §10.

## 12. Registry updates

- `plans/registry.md`: milestone row 028 marked closed with this closure record; subsystem row and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 028 marked closed and a dated verification entry appended.

## Source verification

Verified 2026-12-17 against `2641db10c` (implementation and focused tests) and the WP C iteration-5/iteration-4 receipts under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/`.
