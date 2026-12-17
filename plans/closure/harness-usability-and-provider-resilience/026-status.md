# Harness Usability and Provider Resilience Milestone 026 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/026-python-test-and-verify-resolution.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`. Repository baseline reviewed: `fb9b29a60`. Implementation commit: `2641db10c` (M024–M032). Live acceptance: WP C iteration 5 receipt `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-5/` at clean `2641db10c`; iteration 5 ended on a terminal provider `stream_interrupted` error after 260 ledger rows and wrote no `agentfindings.md`, so focused tests and observed run artifacts are the evidence source.

## 1. Executive finding

Milestone 026 is closed. Python test resolution now emits `["python3", "-m", "pytest"]` for auto, workspace, file and changed-fallback scopes; `CUSTOM_COMMAND_ALLOWLIST` accepts `python3 -m pytest`, `python -m pytest`, `python3 -m unittest` and `python -m unittest` (17 entries total); and `verify` names its Cargo-only resolver when `Cargo.toml` is absent, pointing at `test` or `bash` when Python markers exist. Focused `test_runner` (165) and `tool::verify` (9) tests passed. The iteration-5 workspace shows the new `verify` diagnostic. Iteration 5 did not include a Python test project, so the pytest argv path is covered by focused tests rather than observed live.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Python auto/workspace/file/changed resolve to `python3 -m pytest` | `src/test_runner/resolve.rs` argv and updated resolution tests | pass | Focused tests |
| Custom validation accepts the module forms | `src/test_runner/custom.rs::CUSTOM_COMMAND_ALLOWLIST` 17 entries; `custom_allows_module_pytest_and_unittest_without_console_script` | pass | Focused tests |
| `verify` names Cargo-only resolver | `src/tool/verify.rs` message; `resolver_error_names_cargo_only_and_suggests_test_for_python`; iteration-5 artifact tool_name `verify` | pass | Live diagnostic observed (non-Python fixture) |
| Negative validation still rejects shell/code injection | Existing custom tests; inline `python3 -c` remains error | pass | Focused tests |

## 3. Production implementation evidence

- `src/test_runner/resolve.rs`: Python argv changed to `python3 -m pytest` in `resolve_auto`, `resolve_workspace`, `resolve_file` and the changed fallback; tests updated consistently.
- `src/test_runner/custom.rs`: added the four module allowlist entries and `custom_allows_module_pytest_and_unittest_without_console_script`.
- `src/tool/verify.rs`: missing-`Cargo.toml` diagnostic names the Cargo-only resolver and directs Python-marker projects to `test(scope=auto)` / `python3 -m pytest` / `bash`; test added.

## 4. Verification executed

```bash
cargo test -p codegg --lib test_runner   # 165 passed
cargo test -p codegg --lib tool::verify  # 9 passed
scripts/verify.sh quick                  # passed
```

Iteration-5 artifacts include the live `verify` diagnostic naming the Cargo-only resolver.

## 5. Invariant review

- Custom commands still reject shell metacharacters, inline `-c` code and non-allowlisted commands.
- Python ecosystem detection markers and Rust resolution precedence are unchanged.

## 6. Failure and recovery review

Resolver failure classes, ambiguity errors and sandbox target resolution are unchanged; no process semantics change.

## 7. Migration and compatibility review

Existing `pytest ...` and `uv run pytest ...` custom commands remain valid; output labels remain `auto-python` etc.; the 17-entry allowlist is additive.

## 8. Security review

No new authority or execution path: Python tests still run as direct argv under the supervised runner with the same sandbox and validation.

## 9. Documentation and operations

- `architecture/test_runner.md` records the `python3 -m pytest` resolution, the 17-entry allowlist and a dated 2026-12-17 verification note. `architecture/tool.md` notes the Cargo-only `verify` diagnostic.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| Python test resolution not re-exercised in the iteration-5 fixture (no Python test markers); live confirmation limited to the verify diagnostic | low | Focused tests cover; no iteration remains under the five-run cap |
| Cross-milestone deferred iteration-4 P2/P3 findings | low–medium | Listed in `009-status.md` §10 |

## 11. Roadmap disposition

Milestone 026 is closed and the roadmap row is marked closed. Plan 009 closes with a documented 5-iteration stop in `plans/closure/harness-usability-and-provider-resilience/009-status.md`; deferred iteration-4 P2/P3 items are listed there in §10.

## 12. Registry updates

- `plans/registry.md`: milestone row 026 marked closed with this closure record; subsystem row and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 026 marked closed and a dated verification entry appended.

## Source verification

Verified 2026-12-17 against `2641db10c` (implementation and focused tests) and the WP C iteration-5/iteration-4 receipts under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/`.
