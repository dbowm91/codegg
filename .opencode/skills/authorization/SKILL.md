---
name: authorization
description: Per-operation authority descriptors, capability narrowing, and the durable audit trail in codegg
version: 1.0.0
tags:
  - authorization
  - audit
  - security
  - provenance
---

# Authorization & Audit Guide

Operational guide for changing `crates/codegg-core/src/authorization/` and
`crates/codegg-core/src/audit.rs`. The full contracts live in
`architecture/authorization.md` and `architecture/audit.md`; this skill covers
the invariants that keep the matrix and the trail honest.

## Layout

| Path | Purpose |
|------|---------|
| `crates/codegg-core/src/authorization/policy.rs` | `operation_descriptor` — the per-request classification that everything else keys off |
| `crates/codegg-core/src/authorization/authority.rs` | `CapabilitySet` narrowing/delegation, projection mapping, audit provenance |
| `crates/codegg-core/src/authorization/attribution.rs` | Actor/project attribution for a decision |
| `crates/codegg-core/src/audit.rs` | `AuditAction`, `AuditStore`, `AuditEventBuilder`, query/export, writer config |
| `crates/codegg-core/src/audit_instrumentation.rs` | Instrumented call-site wrappers |
| `src/executor_audit_hooks.rs`, `src/live_execution_audit.rs`, `src/scheduler/job_complete_audit.rs` | Runtime audit emission points |

## Key Invariants

- **`operation_descriptor` is the single classifier.** Every `CoreRequest`
  maps to exactly one `OperationDescriptor` (`crates/codegg-core/src/authorization/policy.rs`). Authority checks,
  audit records, and the projection all read that descriptor rather than
  re-deriving policy from the request variant.
- **The descriptor decides project visibility.** Operations carrying
  project-keyed data are project-scoped. Permission/question responses, tasks,
  notifications, and daemon-global snapshots are *global* and carry no
  project key. Filesystem-locator, credential-adjacent, and cross-project
  operations without a project locator are **opaque and fail closed** for team
  principals (`crates/codegg-core/src/authorization/policy.rs`).
- **Capabilities only narrow.** `narrow_authority` and `child_escalates`
  (`crates/codegg-core/src/authorization/authority.rs`) enforce that a delegated child can never exceed its
  parent. `authorize_child_delegation` is the enforcement point — do not
  add a path that assigns capabilities directly.
- **Denials can be masked deliberately.** `denial_as_not_found`
  exists so an opaque/cross-project denial does not leak existence. Use it
  rather than inventing a new error shape for that case.
- **`RunRerun` authorizes through a same-workspace locator before any manifest read.**
  It stays `via_session` + `agent.invoke`; never send `session_id: None`. After the gate,
  `src/core/daemon_jobs.rs::rerun_session_matches_workspace` checks the live locator, canonical
  bindings and runtime, then lets a recorded source take precedence after the same checks. No
  source-owner equality, direct-project path, or source-session DTO field. See
  `architecture/authorization.md` and ADR-0093.
- **The audit trail never fabricates success.** `AuditFailurePolicy` (`crates/codegg-core/src/audit.rs`) is `FailClosed` (surface the
  storage error) or `FailVisible` (record and report failed, never as
  appended) — and `AuditWriterConfig`'s `Default` impl selects `FailClosed`
  (`crates/codegg-core/src/audit.rs` (`AuditWriterConfig`); `AuditFailurePolicy` itself has no `Default` impl,
  so it must be named explicitly at every construction site). There is no
  third "drop it" option; do not add one.
- **The writer is bounded.** `AuditWriterConfig` (`crates/codegg-core/src/audit.rs`) caps
  concurrent appends (`max_inflight`, default 32) and bounds each by
  `write_timeout_ms` (default 2000). `AuditWriter` turns
  `max_inflight` into a `Semaphore` permit; when saturated,
  `try_append` fails fast with `AuditError::Backpressure` and a `dropped`
  counter rather than buffering. Keep it that way — an
  unbounded queue would make a stalled store invisible.
- **Identity digests are canonical.** `sha256_hex` and `metadata_digest`
  (`crates/codegg-core/src/audit.rs`) hash a `BTreeMap`, so ordering is stable; use them
  rather than hashing a `HashMap` directly.

## Guards

```bash
python3 scripts/check_authorization_matrix.py   # matrix vs operation_descriptor
python3 scripts/check_audit_coverage.py         # every audit-sensitive site emits
python3 scripts/check_audit_invariants.py       # fail-closed / bounded-writer rules
python3 scripts/audit_tokio_tests.py
```

`check_authorization_matrix.py`, `check_audit_coverage.py`, and
`check_audit_invariants.py` are wired into `scripts/verify.sh quick`
(`scripts/verify.sh` (`run_guards`)) and CI (``.github/workflows/ci.yml``).
`audit_tokio_tests.py` is **manual** — run it by hand before opening a change
that adds an operation or touches audit semantics, or a tokio-test gap will
reach CI unnoticed.

`architecture/authorization.md` carries a per-operation matrix. When you add an
operation, update that table in the same change or `check_authorization_matrix.py`
will fail.

Repository initialization uses `project_init_draft` (`direct_project`,
`file.read`) and `project_init_publish` (`direct_project`, `file.modify`). The
draft token is single-use and bound to the authenticated client and canonical
project/workspace scope; the publish request contains no path or file content.

## Testing

`crates/codegg-core/src/authorization/policy.rs` and `crates/codegg-core/src/authorization.rs`
carry inline `#[test]`s; daemon-level authority behavior is covered by
integration tests:

```bash
cargo test -p codegg-tui --test core_daemon -- identity_m003_daemon_authorization
cargo test --test scheduler_jobs -- scheduler_authority_matrix
cargo test --test core_daemon -- identity_m004_audit_foundation
cargo test --test core_daemon -- identity_m005_audit_instrumentation
cargo test -p codegg-core authorization::        # CapabilitySet / narrowing inline tests
cargo test -p codegg-core audit::                # inline audit unit tests
```

The root package's integration tests are **families** — one cargo executable
per subject area, under `tests/<family>/`. `cargo test --test <member>` names
no target, selects zero tests, and still exits 0. The correct form is
`cargo test --test <family> -- <member>`; a test's full path is
`family::member::test_name`.

`identity_m003_daemon_authorization` lives in `crates/codegg-tui/tests/`, so its
command needs `-p codegg-tui --test core_daemon`; `identity_m004` and
`identity_m005` stay in the root package's `core_daemon` family.

## See Also

- `architecture/authorization.md` — authoritative per-operation matrix
- `architecture/audit.md` — audit trail contract
- `architecture/identity.md` — identity types behind attribution
- `architecture/projection.md` — how the matrix reaches frontends
- `.opencode/skills/permission/SKILL.md` — approval modes and sandbox
- `.opencode/skills/session-storage/SKILL.md` — `AuditStore` persistence

## Source verification

Checked 2026-12-18: the authorization/audit guard wiring; inline tests in `crates/codegg-core/src/authorization/policy.rs` and `crates/codegg-core/src/authorization.rs`; `crates/codegg-tui/tests/core_daemon/mod.rs::identity_m003_daemon_authorization`; `tests/core_daemon/mod.rs::{identity_m004_audit_foundation,identity_m005_audit_instrumentation}`; `scripts/audit_tokio_tests.py`.
