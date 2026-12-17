# Harness Usability and Provider Resilience Milestone 030 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/030-session-working-directory-response-clarity.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`. Repository baseline reviewed: `fb9b29a60`. Implementation commit: `2641db10c` (M024–M032). Live acceptance: WP C iteration 5 receipt `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-5/` at clean `2641db10c`; iteration 5 ended on a terminal provider `stream_interrupted` error after 260 ledger rows and wrote no `agentfindings.md`, so focused tests and observed run artifacts are the evidence source.

## 1. Executive finding

Milestone 030 is closed. The `session_working_directory` success response now includes `applies_to: "later_turns"` and a note stating that a set or reset does not retarget tools already captured in the current turn; the description says the same. Focused tests passed (3). The milestone clarifies the semantics; it does not change the underlying later-turns-only targeting that the iteration-4 report questioned.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Set response states applies_to later_turns | `src/tool/session_working_directory.rs` success JSON includes `applies_to: "later_turns"` | pass | Focused tests |
| Response explains same-turn limitation | `note` field names current-turn tools; description matches | pass | Focused tests |
| Get response remains clear | Initial response asserts `applies_to` and note | pass | Focused tests |

## 3. Production implementation evidence

- `src/tool/session_working_directory.rs`: success JSON adds `applies_to` and `note`; description clarifies set/reset applies only to later turns; tests assert the fields on set and initial get.

## 4. Verification executed

```bash
cargo test -p codegg --lib tool::session_working_directory   # 3 passed
scripts/verify.sh quick                                      # passed
```

## 5. Invariant review

- Path validation, symlink-escape refusal and revision compare-and-set are unchanged.
- The tool still only affects later turns; in-flight tools keep their captured directory.

## 6. Failure and recovery review

No behavior change on stale revisions or invalid paths; the response fields are additive JSON keys.

## 7. Migration and compatibility review

No schema or wire change; an additive JSON field and note.

## 8. Security review

No authority change; paths are still validated inside the original workspace.

## 9. Documentation and operations

- `docs/tools.md` records the `applies_to: later_turns` response and same-turn limitation.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| Iteration-4 report asked whether `session_working_directory` should affect file/bash tools in the same turn or be removed; M030 clarifies the response but does not change targeting | low–medium | Recorded in `009-status.md` §10 as a deferred design question |
| Cross-milestone deferred iteration-4 P2/P3 findings | low–medium | Listed in `009-status.md` §10 |

## 11. Roadmap disposition

Milestone 030 is closed and the roadmap row is marked closed. Plan 009 closes with a documented 5-iteration stop in `plans/closure/harness-usability-and-provider-resilience/009-status.md`; deferred iteration-4 P2/P3 items are listed there in §10.

## 12. Registry updates

- `plans/registry.md`: milestone row 030 marked closed with this closure record; subsystem row and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 030 marked closed and a dated verification entry appended.

## Source verification

Verified 2026-12-17 against `2641db10c` (implementation and focused tests) and the WP C iteration-5/iteration-4 receipts under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/`.
