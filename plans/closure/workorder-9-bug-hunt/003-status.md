# Workorder 9 Bug Hunt Milestone H003 — Closure Status

Status: **closed** (2026-12-23)

Source implementation plan:

- `plans/implementation/workorder-9-bug-hunt/003-core-storage-jobs-projection-client.md`

Source subsystem roadmap:

- `plans/subsystems/workorder-9-bug-hunt-roadmap.md#milestone-h003--core-storage-jobs-projection-and-client`

Repository baseline reviewed: `fef668d44` (the worktree carries the Workorder 9 Goal 4 changes).

Implementation commits or pull requests:

- Local Workorder 9 Goal 4 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

H003 is complete. All six assigned findings are fixed with regression coverage: whole-value redaction for secret-keyed fields (5), job-transition validation before either SQLite or in-memory attempt mutation (15, 16), removal of the contradictory post-connect `busy_timeout` override (31), a bounded client frame read (35), and an observable projection delivery failure after durable commit (38). Focused core and client suites pass with no unresolved high or medium finding.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Secret-keyed values are masked regardless of content (5) | `redact_json_inner` checks `is_secret_key` and replaces a string value with `[REDACTED]`; `secret_keyed_values_are_masked_regardless_of_content` | pass | Covers short values, punctuation, long passwords and `client_secret` |
| SQLite `finish_attempt` rejects an invalid job transition without changing either row (15) | `SqliteJobStore::finish_attempt` validates the job transition inside the transaction before writing; `sqlite_invalid_job_completion_leaves_attempt_and_job_unchanged` | pass | Job and attempt match the pre-call state after rejection |
| In-memory `finish_attempt` validates before mutating the attempt (16) | `InMemoryJobStore::finish_attempt` computes and validates the job transition before inserting the attempt; `in_memory_invalid_job_completion_leaves_attempt_and_job_unchanged` | pass | Attempt map and job remain unchanged |
| Every pooled connection keeps the 30 s busy timeout (31) | `connect_and_configure` no longer runs `PRAGMA busy_timeout=5000`; `connect_and_configure_applies_busy_timeout_to_every_pool_connection` | pass | All three acquired connections report 30,000 ms |
| An unterminated frame over the cap is rejected with a typed error (35) | `read_bounded_line` enforces `MAX_FRAME_BYTES = 8 * 1024 * 1024`; `rejects_unterminated_frame_over_limit` | pass | Returns `ClientError::Transport` with `InvalidData` and keeps the buffer bounded |
| A delivery failure after durable commit is observable (38) | `ProjectionReplayService` records the first `deliver_to_stream` error and returns `PublishOutcome::Failed` through `delivery_failure_outcome`; `live_delivery_failure_is_observable_in_publish_outcome` | pass | Error names the durable commit and the subscription failure |
| Focused tests and guards | §4 | pass | 1,245 core, 55 client unit, 25 integration |

## 3. Production implementation evidence

- `crates/codegg-core/src/projection_replay/redactor.rs`: `redact_json_inner` detects secret-keyed object fields with `is_secret_key`, masks a whole string value as `[REDACTED]`, and records the redaction summary; existing authorization-prefix handling remains.
- `crates/codegg-core/src/jobs/store.rs`: both `finish_attempt` implementations validate the matching job-state transition before mutating durable or in-memory state. The SQLite path performs the job-state read and attempt update inside one transaction; an invalid transition maps to `JobStoreError::InvalidTransition` and writes neither row.
- `crates/codegg-core/src/storage/mod.rs`: the post-connect `PRAGMA busy_timeout=5000` line was removed, leaving the builder's 30-second `busy_timeout` on every connection.
- `crates/codegg-client/src/local.rs`: `read_bounded_line` reads through `AsyncBufRead`, counts frame bytes without a newline, rejects a frame above 8 MiB before buffering it and deserializes raw bytes.
- `crates/codegg-core/src/projection_replay/service.rs`: after durable commit the loop records a delivery error, finishes all persisted streams, and returns `PublishOutcome::Failed` from `delivery_failure_outcome` instead of discarding the result.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-core --lib
cargo test -p codegg-core --lib -- jobs
cargo test -p codegg-client
cargo fmt --check --all
git diff --check
scripts/verify.sh quick
```

### Results

- `cargo test -p codegg-core --lib`: 1,245 passed.
- `cargo test -p codegg-core --lib -- jobs`: 54 passed.
- `cargo test -p codegg-client`: 55 unit and 25 integration tests passed.
- `cargo fmt --check --all`: exit 0; `git diff --check`: clean.
- `scripts/verify.sh quick`: exit 0; 151 guards passed, 0 failed.
- These are local runs on the worktree; no hosted CI run was triggered.

## 5. Invariant review

- Every secret-keyed field is redacted before persistence or delivery; clean values and non-secret keys keep their previous behavior.
- Job attempt and job-state changes remain atomic; an invalid transition changes neither attempt nor job.
- A stale job transition cannot overwrite a terminal state; valid transitions keep their behavior.
- Client and daemon frames stay bounded; an over-cap frame is a typed error, not unbounded memory growth.

## 6. Failure and recovery review

- The SQLite transaction and in-memory validation cover the error path where a job was already completed or canceled; the regression tests assert both rows are preserved.
- An over-cap client frame is rejected before a newline arrives and before the line is returned to the parser.
- A live delivery failure no longer disappears after the durable commit; callers observe `PublishOutcome::Failed` with the error.
- The redactor stays synchronous; no daemon restart or background resource is added.

## 7. Migration and compatibility review

- No storage schema, protocol envelope or configuration change. `STORAGE_LAYOUT_VERSION` remains 107.
- The client frame cap matches the daemon's existing frame bound; no wire field changed.
- Redaction changes only which secret-keyed values are masked; clean payloads remain byte-identical.

## 8. Security review

- Bugs 5 and 35 are a secret-leak path and a denial-of-service path; both close without weakening authorization.
- Invalid job transitions cannot corrupt durable state, and redaction applies before persistence and event delivery.
- No new privilege boundary or credential surface is introduced.

## 9. Documentation and operations

- `architecture/storage.md` was corrected first on 2026-12-22: the pragma table and blockquote now state that the 30-second builder timeout governs every pooled connection with no post-connect override, with a dated verification note naming `connect_and_configure` in `crates/codegg-core/src/storage/mod.rs`.
- `bugs.md` records the resolution status for findings 5, 15, 16, 31, 35 and 38 with this evidence.
- No operator command changed.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | Bug 38's delivery-failure outcome is forward-looking: `deliver_to_stream` has no error path today and no production caller inspects `PublishOutcome::Failed`. | No current impact; the result now reports a subscription delivery failure if one occurs. | Consume `PublishOutcome::Failed` at the production caller when `deliver_to_stream` gains error paths. |

## 11. Roadmap disposition

Milestone H003 is closed. H001, H002, H004 and H005 are independent and were closed in the same local Workorder 9 Goal 4 pass. The blocked-work audit found no registered plan whose dependency is H003, so nothing moved to `ready`.

## 12. Registry updates

- `plans/subsystems/workorder-9-bug-hunt-roadmap.md`: H003 status row closed with this closure link.
- `plans/registry.md`: Workorder 9 bug-hunt row and H003 row marked closed; this closure linked.
- `plans/closure/workorder-9-bug-hunt/003-status.md` is the closure record.
