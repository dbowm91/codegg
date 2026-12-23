# Workorder 9 Code Quality Milestone Q003 — Rust Quality Cleanup

Status: active

Repository baseline: `b3189ce02`

Source roadmap:

- `plans/subsystems/workorder-9-code-quality-roadmap.md#milestone-q003--rust-quality-cleanup`

Long-term requirements:

- `plans/003-planning-process.md`

Applicable ADRs:

- None. Local lint and clarity fixes preserve existing contracts.

Primary class: polish

## 1. Objective

Fix the confirmed `cargo clippy -p codegg --lib` loop error and safe local warnings, plus the one `egglsp` catalog lint, without changing behavior or performance characteristics.

## 2. Why this milestone is ready

The clippy baseline was measured on `b3189ce02`. All fixes are local and have focused tests or direct compiler evidence. No protocol or config change is required.

## 3. Current implementation evidence

`cargo clippy -p codegg --lib --message-format=short` fails on:

- `src/node/unix.rs:1592:19` — this loop never actually loops.

It also reports 19 warnings:

- `src/core/daemon_repos.rs:317:13` — duplicated attribute.
- `src/debug/manager.rs:68:5` — field `process_id` never read.
- `src/core/transport/daemon_socket.rs:431:39` — `trim_start` before `split_whitespace`.
- `src/debug/manager.rs:965:62` — `contains()` instead of `iter().any()`.
- `src/tool/deterministic.rs:139:55, 187:55` — needless borrow of `self.codegg_name`.
- `src/tool/task.rs:3236:54, 3278:58, 3291:58` — needless borrow of `self`.
- `src/agent/specialized_runtime.rs:140:1` and `src/document_service.rs:291:5` — too many arguments.
- `src/agent/tool_inspect.rs:210:1` — large enum variant.
- `src/core/daemon_git.rs:280:6, 295:61, 592:6, 616:6` — large `Err` variant.
- `src/debug/dap.rs:20:14, 99:14` — complex type.
- `src/interactive_process.rs:724:26` — deprecated `AsyncFd::new`.

`cargo clippy -p egglsp --lib` also reports `crates/egglsp/src/catalog.rs:349:48` — `bool::then` in `filter_map`.

## 4. Invariants that must not regress

- No behavior or performance regression; prefer the existing allocation and control flow.
- No `#[allow]` suppression is added to hide a warning.
- No public contract change unless the fix is purely type or local naming with all callers updated.
- No unrelated refactor.

## 5. Scope

### In scope

- The loop error and the safe mechanical warnings listed above.
- A local type alias for the complex `HashMap` type in `src/debug/dap.rs` if it changes no runtime representation.
- Remove the duplicated attribute and dead field only after confirming no test or feature path needs them.
- `crates/egglsp/src/catalog.rs` `filter`/`map` rewrite.

### Explicitly out of scope

- Migrating `AsyncFd::new` to a new registration API without a separate safety review.
- Boxing large `Err` variants or large enum variants if it changes allocation or public signatures.
- Refactoring 9-argument functions into public structs without a separate plan.

## 6. Required production changes

### Core/domain

- Fix `src/node/unix.rs` so the loop either actually loops or is a direct expression without changing blocking behavior.
- Remove the duplicated attribute in `src/core/daemon_repos.rs`.
- Remove or correctly use the unread `process_id` field in `src/debug/manager.rs`.
- Remove `trim_start` before `split_whitespace` in `src/core/transport/daemon_socket.rs`.
- Use `contains(&0)` in `src/debug/manager.rs`.
- Remove needless borrows in `src/tool/deterministic.rs` and `src/tool/task.rs`.
- Add local type aliases in `src/debug/dap.rs` if representation is unchanged.

### Storage and migrations

None.

### Protocol and DTOs

None.

### Runtime and concurrency

- Preserve `src/node/unix.rs` socket polling and `src/interactive_process.rs` behavior; the deprecated API remains for a separate milestone.

### Frontend or operator surface

None.

### Security and authorization

None.

### Documentation and static guards

- Record deferred structural warnings in the closure record with the reason each is deferred.

## 7. Ordered work packages

### Work package A — Clippy error and safe warnings

Intent:

Restore a compiling, clean local clippy run for the root library and catalog lint.

Required changes:

- Apply the local fixes listed in §3 and §6.
- Run focused tests for `src/node`, debug manager, daemon socket, tool dispatch, and catalog.
- Run `cargo clippy -p codegg --lib --message-format=short` and `cargo clippy -p egglsp --lib --message-format=short`.

Acceptance evidence:

- The loop error is gone; safe warnings are gone; no new warning or test failure is introduced; remaining warnings are recorded.

### Work package B — Integration verification

Intent:

Prove no regression across the workspace checks and quick gate.

Required changes:

- Run `scripts/verify.sh quick`.
- Run focused tests for every modified module.

Acceptance evidence:

- Quick and focused tests pass; closure record lists exact commands and results.

## 8. Failure, cancellation, restart, and contention semantics

A failed lint fix is reverted or corrected before the next test. No concurrent worker edits these files; comment reduction workers are held to disjoint files.

## 9. Compatibility and migration

No protocol, config, or persisted-data migration. Removing a dead field or duplicate attribute must be checked against all feature gates and tests before landing.

## 10. Required tests

### Focused unit tests

- Node unix socket tests around the changed loop.
- Debug manager breakpoint/cache/lifecycle tests.
- Daemon socket parser and subscription tests.
- Tool deterministic and task tests touched by borrow cleanup.
- `egglsp` catalog tests.

### Integration tests

- `cargo clippy -p codegg --lib` and `cargo clippy -p egglsp --lib`.
- `scripts/verify.sh quick`.

### Restart and recovery tests

Not applicable beyond existing debug/socket tests.

### Contention and cancellation tests

Not applicable; no concurrency semantics change.

### Security and negative tests

No safety or authorization code changes.

### Migration and compatibility tests

No migration; existing tests confirm compatibility.

## 11. Required verification commands

```bash
cargo clippy -p codegg --lib --message-format=short
cargo clippy -p egglsp --lib --message-format=short
cargo test -p codegg --lib -- node
cargo test -p codegg --lib -- debug
cargo test -p codegg --lib -- daemon_socket
cargo test -p codegg --lib -- deterministic
cargo test -p egglsp --lib -- catalog
scripts/verify.sh quick
```

## 12. Documentation updates

- Closure record lists fixed and deferred warnings with evidence.

## 13. Acceptance criteria

The root library has no clippy error and no new warnings; the safe mechanical warnings and catalog lint are fixed; structural warnings are explicitly deferred; focused tests and quick pass; and closure evidence records the exact clippy output.
