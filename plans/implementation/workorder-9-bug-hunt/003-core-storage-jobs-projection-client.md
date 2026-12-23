# Workorder 9 Bug Hunt Milestone H003 — Core Storage, Jobs, Projection and Client

Status: implemented

Repository baseline: `fef668d44`

Source roadmap:

- `plans/subsystems/workorder-9-bug-hunt-roadmap.md#milestone-h003--core-storage-jobs-projection-and-client`

Long-term requirements:

- `plans/003-planning-process.md`

Applicable ADRs:

- None. The fixes preserve existing storage, job and projection contracts.

Primary class: invariant and capability correctness

## 1. Objective

Fix `bugs.md` findings 5 (`codegg-core` projection redactor), 15 and 16 (`codegg-core` job completion validation), 31 (`codegg-core` SQLite busy timeout), 35 (`codegg-client` unbounded socket read), and 38 (`codegg-core` projection replay delivery result).

## 2. Current implementation evidence

- `crates/codegg-core/src/projection_replay/redactor.rs`: `FieldName::Authorization` masks only values with a `Bearer`/`Basic` prefix or at least 16 characters in `[A-Za-z0-9+/=._-]`, so `api_key: sk-abc123`, `password: hunter2!`, or a 40-character password with `!` is returned unchanged (bug 5).
- `crates/codegg-core/src/jobs/store.rs`: SQLite `finish_attempt` validates only the attempt transition and then updates the job state unconditionally (bug 15); in-memory `finish_attempt` inserts the attempt before validating the job transition, leaving a mutated attempt on `InvalidTransition` (bug 16).
- `crates/codegg-core/src/storage/mod.rs`: pool-level `PRAGMA busy_timeout=5000` runs after a 30-second connect-option timeout, downgrading one pooled connection (bug 31).
- `crates/codegg-client/src/local.rs`: `reader.read_line(&mut line).await` has no frame bound, so a daemon that sends bytes without a newline makes the client buffer without limit (bug 35).
- `crates/codegg-core/src/projection_replay/service.rs`: `deliver_to_stream` returns a result that is discarded with `let _ =` after the durable commit (bug 38).

## 3. Invariants that must not regress

- Every secret-keyed field is redacted before persistence and delivery; clean values stay byte-identical.
- A job attempt and job state change remain atomic; an invalid transition changes neither attempt nor job.
- A stale job transition cannot overwrite a terminal state; valid transitions keep their current behavior.
- Client and daemon frame bounds stay bounded; a single frame over the cap is a typed error, not an OOM.

## 4. Scope

### In scope

- `crates/codegg-core/src/projection_replay/redactor.rs`, `jobs/store.rs`, `storage/mod.rs`, `projection_replay/service.rs`; `crates/codegg-client/src/local.rs`; their tests.

### Explicitly out of scope

- New job states, new storage pragmas beyond reconciling `busy_timeout`, new protocol frames, or redactor policy changes for non-secret keys.

## 5. Required production changes

- `redactor.rs`: for secret-keyed fields (`api_key`, `password`, `secret`, `access_token`, etc.) mask the whole value regardless of length or characters, while preserving the existing authorization-prefix rules; add table tests for short, non-class, and long secret values.
- `jobs/store.rs`: SQLite `finish_attempt` validates the job transition before writing either row, inside the same transaction; in-memory `finish_attempt` validates before mutating the attempt. Add failure-path tests asserting both attempt and job are unchanged.
- `storage/mod.rs`: remove the 5-second pool-level override or set it to the same 30-second connect-option value; add a test/inspection proving every pooled connection keeps the intended timeout.
- `crates/codegg-client/src/local.rs`: bound `read_line` with a frame cap consistent with the daemon's frame size; reject an over-cap frame with a typed error; add a test with a no-newline over-cap payload.
- `service.rs`: handle `deliver_to_stream` explicitly after commit, propagating or recording a named failure instead of discarding it; add a test where delivery fails and the result is observable.

## 6. Ordered work packages

### Work package A — Redaction and job atomicity

Fix redactor, SQLite/in-memory completion validation, and add regression tests.

### Work package B — Storage timeout, socket bound, delivery result

Reconcile busy timeout, bound client reads, handle delivery result, and add tests.

### Work package C — Integration verification

Run focused core/client tests and quick.

## 7. Failure, cancellation, restart, and contention semantics

The job validation fixes cover concurrent and error-path completion; the socket bound prevents unbounded memory; no daemon restart is required. The redactor remains synchronous.

## 8. Compatibility and migration

No storage schema or protocol envelope change; the client frame cap matches the daemon's existing bound. Redaction changes only which secret values are masked.

## 9. Security review

Bugs 5 and 35 are direct secret-leak and denial-of-service paths; both close without weakening authorization. Invalid job transitions cannot corrupt durable state.

## 10. Required tests and verification commands

```bash
cargo test -p codegg-core --lib
cargo test -p codegg-client
cargo fmt --check --all
git diff --check
scripts/verify.sh quick
```

## 11. Documentation updates

- `bugs.md` marks findings 5, 15, 16, 31, 35, and 38 fixed with evidence.
- `architecture/jobs.md` or `architecture/storage.md` is corrected if a stated timeout or atomicity claim now has a different exact value.

## 12. Acceptance criteria

Each bug is pinned by a regression test; focused crate tests and quick pass; no job, storage, projection, or client contract regresses.
