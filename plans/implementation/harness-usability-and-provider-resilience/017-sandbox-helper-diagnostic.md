# Harness Usability and Provider Resilience Milestone 017 — Sandbox helper resolution diagnostic

Status: implemented
Repository baseline: `b2a08b80a`

Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#26-reliability-and-recovery`

Applicable ADRs:

- `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`
- `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`
- `plans/adrs/ADR-0097-sandbox-scoped-approval-policy-and-live-mode-changes.md`
- `plans/adrs/ADR-0098-unbounded-execution-budgets-with-opt-in-caps.md`

Original plans and closures:

- `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`

Primary class: polish

## 1. Objective

Make a missing `codegg-sandbox-helper` sibling self-explanatory and actionable, and make the live
driver build and stage the helper so shell and Python tools are usable in live acceptance.

## 2. Why this corrective is ready

WP C iteration 1 built only `--bin codegg`; `target/debug/codegg-sandbox-helper` was absent, so
every `bash` and `python_script` call failed with a bare
`trusted sandbox helper codegg-sandbox-helper could not be resolved: No such file or directory ...`.
`agentfindings.md` finding 1 calls the primary shell tool completely broken in that environment.

## 3. Current implementation evidence

- `src/install.rs::trusted_sandbox_helper_path` validates a sibling and appends only the running
  executable path on failure.
- `src/security/sandbox.rs::sandbox_helper_path` rewrites `installation-owned` to
  `trusted sandbox helper`.
- The WP C driver builds `--bin codegg` only; `scripts/verify.sh` builds and stages
  `codegg-sandbox-helper`.

## 4. Invariants that must not regress

- Resolution stays installation-owned and strict: never fall back to `PATH` or an environment
  override.
- The error remains secret-safe and does not leak environment values.
- No sandbox enforcement is weakened.

## 5. Scope

In scope: append an actionable remediation to the missing-helper error naming the sibling and the
build/install commands; add a unit test for the message; update the live driver to build the helper
and copy it beside `codegg`.

Explicitly out of scope: a sandbox-free execution fallback.

## 6. Required production changes

- `src/install.rs`: enrich `trusted_sandbox_helper_path`'s error with `cargo build --locked -p
  codegg-sandbox-helper --bin codegg-sandbox-helper` and `scripts/verify.sh` guidance.
- WP C driver: build the helper, stage it in `target/debug/`, and assert it is executable before
  launch.

## 7. Ordered work packages

### Work package A — Diagnostic and driver

Acceptance evidence: unit test for the message; rebuild with helper staged; driver check logs its
sha256.

## 8. Failure, cancellation, restart, and contention semantics

Unchanged: a missing helper still fails closed.

## 9. Compatibility and migration

No wire/config/schema change.

## 10. Required tests

- `src/install.rs`: `missing_sandbox_helper_error_names_build_command`.

## 11. Required verification commands

```bash
cargo test -p codegg --lib -- missing_sandbox_helper
scripts/verify.sh quick
```

## 12. Documentation updates

No user-facing doc change required beyond the error text.

## 13. Acceptance criteria

The error tells an operator how to build the helper; the WP C iteration 2 driver has the helper
beside `codegg` and `bash` works.

## 14. Stop conditions

Stop and report if the helper cannot be built from the workspace as configured.

## 15. Closure evidence required

Focused test and `scripts/verify.sh quick` pass; iteration 2 daemon log has no missing-helper error.
