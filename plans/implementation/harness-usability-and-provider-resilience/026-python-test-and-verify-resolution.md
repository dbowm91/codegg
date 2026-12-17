# Harness Usability and Provider Resilience Milestone 026 — Python test and verify resolution

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/026-status.md`
Repository baseline: `fb9b29a60`
Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`
Long-term requirements: `plans/000-long-term-specification.md#26-reliability-and-recovery`
Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`
Original plan: `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
Primary class: capability

## 1. Objective

Resolve Python test runs through `python3 -m pytest` when a console `pytest` is absent, accept that form as a custom test command, and make `verify` name its Cargo-only resolver honestly.

## 2. Why this corrective is ready

WP C iteration 4 at clean `0d0034891` had a valid `pyproject.toml` and `tests/test_greeting.py`, but `test` failed with `sandbox target could not be resolved: pytest`, `test(scope=custom, command="python3 -m pytest …")` was rejected, and `verify` gave only `verify has no deterministic resolver for this project`.

## 3. Current implementation evidence

- `src/test_runner/resolve.rs` emits `vec!["pytest"]` in `resolve_auto`, `resolve_workspace`, `resolve_file` and the changed-scope fallback.
- `src/test_runner/custom.rs::CUSTOM_COMMAND_ALLOWLIST` has `pytest`, `uv run pytest`, `go test`, Cargo, etc., but no `python3 -m pytest`.
- `src/tool/verify.rs` refuses every non-Cargo project with the generic message.

## 4. Invariants that must not regress

- Custom command validation still rejects shell metacharacters, `-c` inline code and non-allowlisted commands.
- Python ecosystem detection markers are unchanged; Rust resolution precedence is unchanged.

## 5. Scope

In: Python argv spelling, the `python -m pytest` allowlist entries, the `verify` error message.
Out: adding a non-Cargo verify resolver, changing sandbox resolution.

## 6. Required production changes

- `src/test_runner/resolve.rs`: Python argv becomes `["python3", "-m", "pytest"]` (file scope appends the path).
- `src/test_runner/custom.rs`: add `python3 -m pytest`, `python -m pytest`, `python3 -m unittest`, `python -m unittest`.
- `src/tool/verify.rs`: when `Cargo.toml` is absent and Python markers exist, say the resolver is Cargo-only and direct the caller to `test` or `bash`.

## 7. Ordered work packages

1. Change the Python argv and update existing resolution tests.
2. Extend the allowlist and add positive/negative custom tests.
3. Update the `verify` diagnostic and add a test.

## 8. Failure, cancellation, restart, contention semantics

Resolver failure classes and ambiguity errors stay unchanged; no process semantics change.

## 9. Compatibility and migration

Existing custom commands `pytest ...` and `uv run pytest ...` remain valid; output labels remain `auto-python` etc.

## 10. Required tests

`src/test_runner/resolve.rs`, `src/test_runner/custom.rs` and `src/tool/verify.rs` unit tests.

## 11. Required verification commands

```bash
cargo test -p codegg --lib test_runner
cargo test -p codegg --lib tool::verify
```

## 12. Documentation updates

`architecture/tool.md` test-runner section dated note; `docs/tools.md` if it names pytest.

## 13. Acceptance criteria

In a Python project without `pytest` on PATH, `test(scope=auto)` and `test(scope=file)` resolve to `python3 -m pytest`, the custom form validates, and `verify` names its Cargo-only scope.

## 14. Stop conditions

Report if the sandbox rejects `python3 -m pytest` or if allowlist tests require weakening negative cases.

## 15. Closure evidence required

Focused tests and the clean iteration-5 receipt.

## 16. Handoff notes

Update all argv assertions consistently; do not leave stale `vec!["pytest"]` tests.
