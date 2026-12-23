# A toolchain failure is its own class (A011)

Status: **ready**. Registered 2026-12-08.
Repository baseline: `ab490ee0d` on `feat/auto-20261128-eff72923`.

Source record: A004's closure record
(`plans/closure/agent-findings-corrective/003-status.md`) records the
environment-failure half and does not repair it: `src/test_runner/runner.rs`
already inserts a `toolchain-shim` failure whose message says the
failure is not a compile error in the code under test, and a new
`FailureClass` variant is an `architecture/` contract change the
A004 plan did not name.

Applicable contracts: `architecture/test_runner.md` §"FailureClass"
(thirteen variants at this baseline), `src/test_runner/types.rs` and
`src/test_runner/parse.rs`.

## 0. What this pass covers

| Origin | Claim | State on this tree |
|---|---|---|
| A004 closure | a toolchain/setup failure is reported as an environment failure, not as a test failure | not met: `FailureClass` has no variant for it, so the report's class falls through |
| `src/test_runner/runner.rs` | the runner inserts a `toolchain-shim` entry | present; the prose says the failure is not a compile error in the code under test |

## 1. Adjudication

`src/test_runner/types.rs::FailureClass` has thirteen variants:
`Passed`, the three Rust failure kinds, the three pytest kinds,
`NonzeroExit`, the two timeouts, `SpawnError` and
`UnknownFailure`. None of them says "the toolchain or the setup was
unavailable", so a shim failure is either `RustCompileError` (wrong: it
is not the code under test) or `UnknownFailure` (uninformative).
`architecture/test_runner.md` documents the same thirteen.

The shim is the runner's own signal, so the classification is local: the
presence of the `toolchain-shim` entry decides the class, and the
compile output beneath it is still recorded.

## 2. Objective

A toolchain/setup failure is one first-class `FailureClass` variant, so
a report cannot present it as a compile or test failure in the code under
test, and the architecture's variant table names it.

## 3. Invariants that must not regress

- The shim entry stays in the report; the class is added, not substituted.
- A genuine compile error is still `RustCompileError`; a genuine test
  failure is still the matching failure kind.
- Existing variant names, their serialized tags and their order of meaning are
  unchanged.
- The report's headline follows the class, and the bounded prose is unchanged.
- No test is removed, narrowed or ignored.

## 4. Scope

### In scope

- One new variant and its `Display`.
- The classification at the shim's own site and every exhaustive consumer.
- The architecture table and the focused tests.

### Explicitly out of scope

- A general retry policy for toolchain failures.
- Changing the shim's message or the runner's setup behavior.
- A new report format or a new wire field.

## 5. Work packages

### WP-A — the variant and its word

Add `ToolchainUnavailable` to `FailureClass` and
`toolchain_unavailable` to its `Display`. Place it beside
`SpawnError`, the other environment-shaped variant.

Acceptance evidence: a unit test for the word and a serialization round-trip.

### WP-B — the classification

When the report carries the `toolchain-shim` entry, classify the report
as `ToolchainUnavailable` regardless of the compile lines beneath it.
Do not double-classify a real test failure that happens to follow a shim
entry; the shim decides only its own report.

Acceptance evidence: a report with the shim gets the new class; a report with a
real compile error still gets `RustCompileError`; a report with a real
test failure still gets `RustTestFailure`.

### WP-C — consumers

Find every exhaustive match on `FailureClass` with
`cargo check --workspace --all-targets`, and give each one the new arm.
The report headline, the JSON envelope and the TUI rendering must name the
environment failure rather than "unknown".

Acceptance evidence: the workspace check compiles; a rendered report names the
new word.

### WP-D — the architecture contract

Update `architecture/test_runner.md`'s variant table from thirteen to
fourteen and state the rule: a toolchain/setup failure is not a failure in the
code under test.

Acceptance evidence: the table and the enum agree; the doc's source
verification is re-stamped because it was re-checked.

## 6. Failure, restart and contention semantics

- **Shim present and a compile line present:** the class is
  `ToolchainUnavailable`; the compile line is still in the body.
- **Shim absent:** classification is unchanged.
- **Two shim entries:** one class; the body keeps both bounded entries.
- **A persisted report read by an older build:** the new tag is unknown to it.
  If the report is a durable contract with a strict reader, stop for an ADR;
  otherwise the additive tag is acceptable and is recorded.

## 7. Compatibility and migration

The enum is additive and serde-serialized. No existing tag changes. No
migration. A stored report that carries the new tag is forward-only; the
closure record states that.

## 8. Required tests

### Focused unit tests

- `Display` and serde round-trip for the new variant.
- Shim present -> new class.
- Shim absent + compile error -> `RustCompileError`.
- Shim absent + test failure -> `RustTestFailure`.
- Rendered report names the new word.

### Integration tests

- The test-runner family's report path with a shim entry.

### Compatibility tests

- An existing report JSON without the new tag still parses.

## 9. Required verification

```bash
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked test_runner
CARGO_BUILD_JOBS=2 cargo check --workspace --all-targets
cargo fmt --check
python3 scripts/check_comment_budget.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
scripts/verify.sh quick
```

`scripts/verify.sh full` on the closing commit.

## 10. Documentation updates

`architecture/test_runner.md` (the table and the rule). If
`docs/tools.md` names the test report's classes, add the new word there.

## 11. Acceptance criteria

- The new variant exists, displays as `toolchain_unavailable`, and
  round-trips.
- A shim report is classified as the new variant; real compile and test
  failures keep their classes.
- Every exhaustive consumer compiles.
- The architecture table has fourteen variants and the rule.
- `scripts/verify.sh full` is green on the closing commit.

## 12. Stop conditions

The agent must stop and report rather than improvise when:

- the enum is a frozen persisted contract with a strict reader;
- the shim entry does not reliably identify the environment failure;
- a consumer outside the test runner owns the taxonomy;
- the change would rename or re-tag an existing variant.

## 13. Closure evidence required

- Dated work-package blocks in
  `plans/closure/agent-findings-corrective/010-status.md`.
- The variant, its tests and the consumer check.
- The updated architecture table.
- The full-gate result.

## 14. Handoff notes

- The shim entry is the runner's own signal; do not infer the class from the
  compile text.
- `UnknownFailure` stays for genuinely unclassifiable reports. The new
  variant does not replace it.
- A004 recorded this as "named without a new failure class"; this pass is the
  contract change that makes the naming possible.
