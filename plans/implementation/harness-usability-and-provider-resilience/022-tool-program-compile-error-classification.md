# Harness Usability and Provider Resilience Milestone 022 — Tool Program compile-error classification

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/022-status.md`
Repository baseline: `faf52b3c6`

Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#26-reliability-and-recovery`

Applicable ADRs:

- `plans/adrs/ADR-0098-unbounded-execution-budgets-with-opt-in-caps.md`

Original plans and closures:

- `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
- `plans/closure/harness-usability-and-provider-resilience/019-status.md`

Primary class: polish

## 1. Objective

Report a Tool Program compile/validation failure as an ordinary tool input error with the compiler
reason, not as an unavailable execution backend, and state the restricted grammar's limitations in
the tool description.

## 2. Why this corrective is ready

WP C iteration 3 at clean `2d3f0a683` submitted a ternary program and got
`execution backend unavailable: Tool error: tool formatting failed: program compilation failed:
conditional expressions (ternary) are not supported in version 1`. The same framing appeared for
`+=` and unsupported function calls (`list(files)`, `str(type(...))`). The compiler error is
already `ToolError::Format`; `src/tool/broker.rs::terminal_error_value` sends the
`other` arm to `ToolValue::infrastructure_error`, which marks the turn as
`InfrastructureError` and prefixes the backend wording. The description also lists `str` as an
allowed builtin while the compiler rejects `list()`/`str()` calls, so the model discovers the
subset by trial and error.

## 3. Current implementation evidence

- `src/tool/tool_program.rs::execute_impl`: `compile_program(source)` failure maps to
  `ToolError::Format(format!("program compilation failed: {}", ...))`.
- `src/tool/broker.rs::terminal_error_value`: `ToolError::Execution(_)` maps to
  `ToolValue::execution_error`; every other variant except the explicitly handled ones falls to
  `ToolValue::infrastructure_error(format!("Tool error: {other}"))`.
- `src/tool/broker.rs` dispatch classification: `ToolError::Format(_) => "validation"`
  (already classified as validation for retry accounting).
- `src/tool/tool_program.rs` description lists `len, str, int, bool` as allowed calls.

## 4. Invariants that must not regress

- A real backend/infrastructure failure still maps to `ToolTerminalStatus::InfrastructureError`
  (e.g. `BackendUnavailable`, `Io`, `Network`).
- `ToolError::Format` remains non-retryable and keeps its `validation` retry class; no scheduler
  or submission behavior changes.
- The program grammar, IR, scheduler submission, and output caps are unchanged; compile errors
  still report the compiler's own reason.
- No authority or effect-class change.

## 5. Scope

In scope: map `ToolError::Format` to a normal tool execution error in the broker; keep a clear
`program compilation failed: <reason>` message; add the restricted-grammar limits to the
`tool_program` description; focused broker and tool_program tests.

Explicitly out of scope: adding ternary/augmented-assignment support, new builtins, a result
handle/preview-expansion protocol, and subagent scheduler parity for `tool_program`.

## 6. Required production changes

- `src/tool/broker.rs::terminal_error_value`: map `ToolError::Format(message)` to
  `ToolValue::execution_error(format!("Invalid tool input: {message}"))`; keep
  `Execution` as today and leave backend/io/network as infrastructure errors.
- `src/tool/tool_program.rs`: description states grammar version 1 limitations (no ternary,
  no augmented assignment, no `list()` or `str()` calls; use `len`, `int`, `bool` and
  explicit loops) and that compile errors are validation errors with the compiler reason.
- Tests in `src/tool/broker.rs` and `src/tool/tool_program.rs`.

## 7. Ordered work packages

### Work package A — Broker classification and grammar docs

Acceptance evidence: a `ToolError::Format` terminal value has `ToolTerminalStatus::Error` and
an `Invalid tool input` message, not `InfrastructureError`; a compile error test keeps the
compiler reason; the description test names the unsupported constructs.

## 8. Failure, cancellation, restart, contention semantics

Unchanged: compile failure happens before scheduler submission and creates no job; cancellation
and submission paths are untouched.

## 9. Compatibility and migration

No storage, wire, or schema change. `ToolError` variants are unchanged; only the terminal status
mapping for `Format` changes (and `Format` is already non-retryable).

## 10. Required tests

- `src/tool/broker.rs`: update `terminal_error_mapping_preserves_execution_and_backend_classes`
  or add `format_error_is_an_input_validation_error`.
- `src/tool/tool_program.rs`: extend `tool_program_expression_compile_error_names_compiler_reason`
  and add `description_states_restricted_grammar_limits`.

## 11. Required verification commands

```bash
cargo test -p codegg --lib -- tool_program
cargo test -p codegg --lib -- terminal_error_mapping
cargo test -p codegg --lib -- format_error
scripts/verify.sh quick
```

## 12. Documentation updates

The tool description is the user-facing contract; update it in place.
`architecture/tool_programs.md` if it names the terminal error classes.

## 13. Acceptance criteria

A compile/validation failure is reported as an ordinary tool error with the compiler reason, not
as an unavailable backend; the description names the version-1 grammar limits; focused tests and
quick guard pass.

## 14. Stop conditions

Stop and report if any consumer treats `ToolError::Format` as an infrastructure fault or if the
mapping change breaks a retry/recovery expectation.

## 15. Closure evidence required

Focused tests and `scripts/verify.sh quick` pass; the next WP C iteration's `tool_program`
compile-error probe has no "backend unavailable" framing.
