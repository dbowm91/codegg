# Harness Usability and Provider Resilience Milestone 017 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/017-sandbox-helper-diagnostic.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Repository baseline reviewed: `b2a08b80a`.
Implementation commit: `65c9cddef` — fix(harness): apply M014-M018 corrective plans from WP C iteration 1.
Live acceptance at clean `2d3f0a683`: WP C iteration 3 receipt
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-3/`.

## 1. Executive finding

Milestone 017 is closed. A missing `codegg-sandbox-helper` sibling now fails with a
self-explanatory error naming the sibling, the build command and `scripts/verify.sh`. The WP C
driver builds and stages the helper beside `codegg` and asserts it is executable before launch.
Iteration 3's receipt records `helper_sha256=12d3d5891f5b75434845be083d3fb7a0d2f8cc9e3b7f81656d7e79a9cf08f043`,
no missing-helper error in `daemon-log.txt`, and working `bash` calls in the parent and the three
research child sessions.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Missing helper error is actionable | `src/install.rs::sandbox_helper_resolution_error` appends the sibling path and the build command `cargo build --locked -p codegg-sandbox-helper --bin codegg-sandbox-helper` plus `scripts/verify.sh`; test `missing_sandbox_helper_error_names_build_command` | pass | Error stays installation-owned |
| Resolution never falls back to PATH or an override | `src/install.rs::trusted_sandbox_helper_path` still requires the sibling beside the running executable | pass | No sandbox fallback |
| Error is secret-safe | Message contains only the sibling name/path and build instructions | pass | No environment values |
| WP C driver builds and stages the helper | `iteration-3/driver/run-009-wp-c.sh` phase 0 builds `codegg` and `codegg-sandbox-helper`; provenance records the helper sha256 | pass | Same driver used for iteration 4 |
| Live shell/Python tools work with the helper staged | Iteration-3 `daemon-log.txt` has no missing-helper error; child sessions executed `bash` and `python_script`-capable tool paths | pass | `bash` calls in all three evidence children |
| No sandbox enforcement weakened | No change to `src/security/sandbox.rs` enforcement | pass | Diagnostic-only change |

## 3. Production implementation evidence

- `src/install.rs`: `sandbox_helper_resolution_error` appends remediation naming the build
  command and `scripts/verify.sh`; `trusted_sandbox_helper_path` uses it.
- `src/install.rs` tests: `missing_sandbox_helper_error_names_build_command`.
- WP C driver `.../wp-c-agentfindings/iteration-3/driver/run-009-wp-c.sh`: builds and stages the
  helper and asserts it is executable before launch.

## 4. Verification executed

```bash
cargo test -p codegg --lib -- missing_sandbox_helper
scripts/verify.sh quick
```

- `missing_sandbox_helper_error_names_build_command` passed.
- `scripts/verify.sh quick` passed at the implementation commit.
- Live: iteration-3 `provenance.txt` records `helper_sha256`; `daemon-log.txt` has no
  missing-helper error; `verdict.txt` `timeout_log_lines=0`, `stop_log_lines=0`.

## 5. Invariant review

- Helper resolution remains installation-owned and strict; no PATH or environment fallback.
- The error remains secret-safe.
- No sandbox enforcement is weakened.

## 6. Failure and recovery review

Unchanged: a missing helper still fails closed, now with remediation text. The driver checks the
staged helper before starting the turn.

## 7. Migration and compatibility review

No wire, configuration or schema change.

## 8. Security review

The change only enriches an error message with a build command; it grants no execution path and
no helper trust exception.

## 9. Documentation and operations

No user-facing doc change was required beyond the error text itself.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| None for M017. The helper must still be built and staged beside the binary by the operator or driver | informational | Recorded by the error message and the WP C driver phase 0 |

## 11. Roadmap disposition

Milestone 017 is closed and the roadmap row is marked closed.

## 12. Registry updates

- `plans/registry.md`: milestone row 017 marked closed with this closure record; subsystem row
  and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 017 marked closed;
  dated verification entry appended.

## Source verification

Verified 2026-12-17 against `65c9cddef` and the iteration-3 receipt
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-3/`
(`provenance.txt`, `daemon-log.txt`, `verdict.txt`).
