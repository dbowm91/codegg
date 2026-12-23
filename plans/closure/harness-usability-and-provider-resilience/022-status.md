# Harness Usability and Provider Resilience Milestone 022 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/022-tool-program-compile-error-classification.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Accepted ADR: `plans/adrs/ADR-0098-unbounded-execution-budgets-with-opt-in-caps.md`.

Repository baseline reviewed: `faf52b3c6`.
Implementation commit: `0d0034891` (M020–M023 implementation).
Live acceptance at clean `f979659ba`: WP C iteration 4 receipt
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-4/`.

## 1. Executive finding

Milestone 022 is closed. `terminal_error_value` maps `ToolError::Format` to an
`Invalid tool input` execution error rather than an unavailable execution backend, and the
`tool_program` description states the restricted grammar. The iteration-4 report records
`tool_program` as correct and high quality: its read-only capability gate refused `write`, its
ternary and emit-after-emit failures reported precise compile errors, and the iteration-3
execution-backend classification complaint did not repeat. The report retains only P3
error-prefix duplication and a note that `emit` is terminal in the schema.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Compile errors are input validation errors | `src/tool/broker.rs::terminal_error_value` maps `ToolError::Format` to `Invalid tool input: ...`; test `format_error_is_an_input_validation_error` | pass | No `InfrastructureError` framing |
| Compiler reason is preserved | `src/tool/tool_program.rs` maps compile failure to `ToolError::Format("program compilation failed: ...")`; expression compile-error test | pass | Error text keeps the compiler reason |
| Description states restricted grammar | `src/tool/tool_program.rs` description; test checks limits | pass | Ternary, augmented assignment and list/str calls documented |
| Iteration-4 report confirms classification holds | Iteration-4 `agentfindings.md` §1 item 5, §3 item 11, §4 tool_program row | pass | Gate correct and compile errors precise |
| Clean full live receipt | Iteration-4 `verdict.txt` | pass | Wall 6,094,533 ms; 298 ledger rows; zero failed/timeout/stop lines |

## 3. Production implementation evidence

- `src/tool/broker.rs::terminal_error_value`: `ToolError::Format(message)` ->
  `ToolValue::execution_error(format!("Invalid tool input: {message}"))`; real backend, IO
  and network failures remain infrastructure errors.
- `src/tool/tool_program.rs`: grammar and compile-error classification in the description;
  compile failure retains the compiler reason.
- Tests in `src/tool/broker.rs` and `src/tool/tool_program.rs` passed.

## 4. Verification executed

```bash
cargo test -p codegg --lib -- tool_program
cargo test -p codegg --lib -- terminal_error_mapping
cargo test -p codegg --lib -- format_error
scripts/verify.sh quick
```

- Iteration-4 verdict: submitted `2026-12-17T13:53:23Z` at clean `f979659ba`, terminal
  `2026-12-17T15:34:58Z`, wall 6,094,533 ms, `ttfs_ms=19000`, `admission_status=completed`,
  298 ledger rows at `deepseek/deepseek-v4.1-flash` with effort `max`, `unrecovered_failed_rows=0`,
  `final_ledger_outcome=ok`, `timeout_log_lines=0`, `stop_log_lines=0`, `LEAK_FILES=none`,
  and `agentfindings.md` at 36,569 bytes (sha256 `22ba4ae0...`).
- Iteration-4 report §1 item 5 and §3 item 11 record the good gate and precise compile
  errors.

## 5. Invariant review

- Real backend, IO and network failures still map to `InfrastructureError`.
- `ToolError::Format` remains non-retryable with the `validation` retry class.
- Program grammar, IR, scheduler submission and output caps are unchanged.

## 6. Failure and recovery review

Compile failure occurs before scheduler submission and creates no job; cancellation and
restart behavior are unchanged.

## 7. Migration and compatibility review

No storage, wire or schema change; only the terminal-status mapping for `Format` changed.

## 8. Security review

The read-only capability gate still refuses `write` inside a Tool Program; no authority change.
Receipt key-leak audit `LEAK_FILES=none`.

## 9. Documentation and operations

- `architecture/tool_programs.md` and `architecture/tool.md` carry the classification and
  grammar contract with dated verification.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| Error strings still carry nested `tool execution failed:` prefixes | low | Recorded from iteration 4; not corrected by M022 |
| Other iteration-4 P0–P3 findings | high/low | Tracked as successor correctives M024+; Plan 009 active for WP C iteration 5 |

## 11. Roadmap disposition

Milestone 022 is closed and the roadmap row is marked closed. Plan 009 remains active for
iteration 5.

## 12. Registry updates

- `plans/registry.md`: milestone row 022 marked closed with this closure record; subsystem row
  and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 022 marked
  closed and a dated verification entry appended.

## Source verification

Verified 2026-12-17 against `0d0034891` (implementation), `src/tool/broker.rs`,
`src/tool/tool_program.rs`, and the iteration-4 receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-4/` (`verdict.txt`, `agentfindings.md`).
