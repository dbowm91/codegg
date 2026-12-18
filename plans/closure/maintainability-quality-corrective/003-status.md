# Maintainability and Quality Milestone 003 — Closure Status

Status: closed

Source implementation plan:

- `plans/implementation/maintainability-quality-corrective/003-durable-notification-lease-state-core.md`

Source subsystem roadmap:

- `plans/subsystems/maintainability-quality-corrective-addendum.md#milestone-3--durable-notification-lease-state-core`

Repository baseline reviewed: `b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde`
Implementation baseline: `2bb4b6857ed28fa8f0d6d00839e5244f324f6f8b`

Implementation commit:

- `6ead16599` — refactor(scheduler): share durable notification lease/state core

## 1. Executive finding

M003 is closed. `codegg_core::notification_state` now owns only the policy-neutral pieces that were identical in both durable notification queues: the six persisted state names and snake_case serde tokens, the three shared default queue bounds, and the pure lease/timestamp arithmetic applied by a state transition. `JobNotificationService` and `ToolProgramNotificationService` keep their own record structs, caches, session indexes, SQLite tables, SQL text, CAS predicates, restart and expiry reconciliation, authorization checks, delivery content, and job-only continuation/summary policy. Both public Rust state names remain type aliases to `NotificationQueueState`, so persisted tokens, serde output, and public call signatures are byte-compatible.

New core unit tests, adapter policy-exclusion tests, SQLite contention/expiry/session-bound/negative parity tests, and claimed-to-delivered restart tests pass. The rapid repository gate and all formatting, boundary, planning, legibility, documentation, skill, comment-budget, and test-portfolio guards pass. No schema migration, table, column, protocol DTO, configuration key, or public signature changed, and no ADR was required. Per workorder 3 local-iteration rules, the full verify gate, hosted CI, push, and the broad scoped/full library sweeps were not run; verified scope is recorded in §4.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Job and Tool Program services use one shared implementation for only equivalent lease/state bounds | `crates/codegg-core/src/notification_state.rs`; both service policy defaults delegate `NotificationQueueBounds::default()`; equivalence matrix in §3 | pass | Shared surface is bounds, six states/tokens, and pure transition arithmetic only |
| Both record models, stores, tables, delivery routes, and job continuation state remain distinct | Separate `JobTerminalNotice`/`JobBackgroundSubscription` vs `ToolProgramNotification` records; `job_notification`/`job_background_subscription` vs `tool_program_notification` tables; `JobContinuationPolicy`, summary bound, delivery formatting, injection behavior, and `NotificationRouter` untouched | pass | Deliberately separate list in §3; `src/core/notification.rs` not edited |
| Persisted state tokens and serde representations remain byte-compatible | Six-state fixture table in §3; `notification_state::tests::state_tokens_round_trip_and_match_persisted_serde_names`; job `state_tokens_match_shared_serde_and_tokens`; tool `notification_state_tokens_match_shared_serde`; existing raw-token SQLite tests | pass | Alias targets keep `#[serde(rename_all = "snake_case")]`; `from_token` rejects JSON-quoted and unknown strings |
| Service defaults, pending/payload/lease bounds, and job-only bounds unchanged | Policy-exclusion tests in both services: job JSON has 4 fields including `max_summary_chars = 2_048`; tool JSON has 3 fields; both match 16 / 300_000 / 8_192 | pass | `JobContinuationPolicy` remains job-owned |
| CAS behavior, idempotency, and terminal semantics unchanged | Single `UPDATE ... WHERE id = ? AND state = ?from` CAS per service remains the authority; rows_affected gates cache update; duplicate claim/ack tests return false; duplicate terminal/record idempotency tests pass | pass | SQL strings identical to pre-change; helper performs no I/O |
| Restart reconciliation continues to respect acknowledged/terminal records and per-service lifecycle | Job `sqlite_persistence_survives_service_restart` and new `sqlite_claimed_and_delivered_state_survive_restart_without_recreation`; tool c13 restart family and new `parity_claimed_and_delivered_state_survive_restart_without_recreation` | pass | Delivered notices are absent from pending after restart and cannot be re-claimed or re-acknowledged |
| Focused parity, restart, contention, expiry, and negative tests pass | Integration results in §4: job family 15 passed; tool family 15 passed; root notification filter 58 passed; core unit 3 passed; service unit 15 + 14 passed | pass | Includes exactly one race winner, durable expiry, durable session bound, and empty-session rejection before persistence |
| Core remains domain-only and dependency-clean | `scripts/check-core-boundary.sh` passed; `codegg_core::notification_state` imports only `serde` and has no pool, lock, async, or delivery code; no `Cargo.toml` change | pass | Additive public module exported from `crates/codegg-core/src/lib.rs` |
| No schema migration, protocol DTO, or configuration change | Diff touches no migration, table definition, protocol crate, or config key; `STORAGE_LAYOUT_VERSION` measured unchanged at 105 | pass | Rollback is a source revert with no data migration |
| Public compatibility aliases preserve type identity and serde compatibility | `JobNotificationState` and `NotificationState` are `pub type` aliases to `NotificationQueueState`; wrapper conversion functions retain signatures; compiled root crate and tests | pass | Disposition table in §3 |
| Documentation and guards updated | Module docs in all three files; `architecture/overview.md` counts and dated source verification; comment/test-portfolio budgets banked through their sanctioned commands; all listed guards pass | pass | No architecture contract or skill change required because ownership and persisted semantics did not change |

## 3. Production implementation evidence

### Shared policy-neutral primitive

Added `crates/codegg-core/src/notification_state.rs` and exported `pub mod notification_state;` from `crates/codegg-core/src/lib.rs`.

- `NotificationQueueBounds` with `Default` values `max_pending_per_session: 16`, `claim_lease_ms: 300_000`, `max_payload_bytes: 8_192`.
- `NotificationQueueState` with variants `Pending, Claimed, Delivered, Suppressed, Expired, Failed`; `#[serde(rename_all = "snake_case")]`; `ALL`, `as_str(self) -> &'static str`, `from_token(&str) -> Option<Self>`, `is_terminal(self) -> bool`, `claim_lease_until(self, now, claim_lease_ms) -> Option<i64>` (saturating addition), `delivered_at(self, now) -> Option<i64>`, and `lease_transition(self, now, claim_lease_ms) -> NotificationLeaseTransition`.
- `NotificationLeaseTransition` records `sets_claim`, `clears_claim`, `claim_lease_until`, `delivered_at`, and `increments_retry`. The rules are: `Claimed` sets claim and increments retry; `Delivered` clears claim and records `delivered_at`; `Pending` and `Expired` clear claim; `Suppressed` and `Failed` leave claim fields untouched; only `Delivered` sets `delivered_at`.
- The module owns no database handle, lock, record type, payload, routing, or delivery policy; its module doc states that both services keep their own records, tables, SQL CAS predicates, and lifecycle authority.

### Adapter wiring

**Job terminal notification service (`src/scheduler/job_notifications.rs`).** The policy default reads the three bounds from `NotificationQueueBounds::default()` and keeps `max_summary_chars: 2_048`. `JobNotificationState` is now `pub type JobNotificationState = NotificationQueueState;`. `job_notification_state_to_str` delegates to `as_str()` and the private `job_notification_state_from_str` delegates to `from_token()`. `apply_job_lease_transition` applies the shared transition to the cached notice; `persist_notice` derives the durable `delivered_at` column through `state.delivered_at(notice.updated_at)`; `transition_to` computes `to.lease_transition(now, self.policy.claim_lease_ms)` once and uses its `claim_lease_until` and `delivered_at` values as the existing SQL bind values. The SQL text, CAS predicate, in-memory CAS fallback, subscription/lease/continuation logic, and delivery behavior remain unchanged.

**Tool Program notification service (`src/scheduler/tool_program_notifications.rs`).** The policy default reads the same three shared bounds and keeps its three-field public shape. `NotificationState` is now `pub type NotificationState = NotificationQueueState;`, and `notification_state_to_str` delegates to `as_str()`. `apply_notification_lease_transition` applies the shared transition to the cached record; `persist_record` derives `delivered_at` through `state.delivered_at(notification.updated_at)`; `transition_to` computes the same shared transition and binds its lease and delivery values into the unchanged SQL. The tool record fields, injection reservation/event-id handling, cache/index, recovery, classification, and delivery path remain unchanged.

### Field/state equivalence matrix

| Surface | Job notification service | Tool Program notification service | Shared? | Evidence |
|---|---|---|---|---|
| Default pending cap | 16 | 16 | yes — `NotificationQueueBounds` | Core bounds default test; both policy tests |
| Default claim lease | 300_000 ms | 300_000 ms | yes — `NotificationQueueBounds` | Core bounds default test; both policy tests |
| Default payload limit | 8_192 bytes | 8_192 bytes | yes — `NotificationQueueBounds` | Core bounds default test; both policy tests |
| Summary bound | `max_summary_chars = 2_048` | absent | excluded — job only | Job policy JSON has 4 keys; tool policy JSON has 3 |
| Continuation policy | `JobContinuationPolicy`, continuation fields, held delegated terminals | absent | excluded — job only | Source unchanged; `JobContinuationPolicy` untouched |
| State set and encodings | Six snake_case states; raw SQL token and serde name | Same six states; raw SQL token and serde name | yes — shared enum through per-service public aliases | Fixture table below; three state-token tests |
| Claim transition arithmetic | `Claimed` sets `claim_owner` (owner or prior owner), sets lease to saturating `now + claim_lease_ms`, increments `retry_count` | same | yes — `lease_transition` + per-adapter apply helper | Core lease test; service lifecycle tests |
| Delivery transition arithmetic | `Delivered` clears owner/lease, sets `delivered_at = now` | same | yes — `lease_transition` + per-adapter apply helper | Core lease test; duplicate-ack and restart tests |
| Reset/clear rules | `Pending`/`Expired` clear owner/lease; `Suppressed`/`Failed` keep claim fields; `delivered_at` only on delivery | same | yes — `lease_transition` + per-adapter apply helper | Core lease test; CAS raw-row checks |
| Persisted records and tables | `JobTerminalNotice` and `JobBackgroundSubscription` in `job_notification` / `job_background_subscription` | `ToolProgramNotification` in `tool_program_notification` | no — separate | Record and table ownership untouched; SQL queries in integration tests |
| SQL CAS and transaction ownership | `UPDATE job_notification ... WHERE notice_id = ?1 AND state = ?7`; `SqlitePool` owned by service | `UPDATE tool_program_notification ... WHERE notification_id = ?1 AND state = ?7`; `SqlitePool` owned by service | no — separate | Service diffs; race/idempotency tests; §6 CAS review |
| Session-bound enforcement | `enforce_session_bound` scans that service's index and suppresses oldest pending | separate implementation over its index | no — only the bound value is shared | Existing job session-bound test; new tool durable suppression test |
| Expiry and restart recovery | `recover_from_store`, `reconcile_terminals`, `recover_expired` | `recover_from_pool`, `recover_from_terminal_jobs`, `recover_expired` | no — separate | Existing and new restart/expiry tests |
| Delivery content and injection | `format_job_notice_content`, summary truncation, `injection_key`/`injected_event_id` | Result classification, tool content, `injection_key`/`injected_event_id` | no — separate | No presentation/content source edited |
| Presentation routing | `NotificationRouter` in `src/core/notification.rs` | same router | no — explicitly excluded | File untouched |

### Pre/post persisted state and serde fixtures

| State | Pre-change SQL token / serde JSON | Post-change SQL token / serde JSON | Result |
|---|---|---|---|
| Pending | `pending` / `"pending"` | `pending` / `"pending"` | byte-identical |
| Claimed | `claimed` / `"claimed"` | `claimed` / `"claimed"` | byte-identical |
| Delivered | `delivered` / `"delivered"` | `delivered` / `"delivered"` | byte-identical |
| Suppressed | `suppressed` / `"suppressed"` | `suppressed` / `"suppressed"` | byte-identical |
| Expired | `expired` / `"expired"` | `expired` / `"expired"` | byte-identical |
| Failed | `failed` / `"failed"` | `failed` / `"failed"` | byte-identical |

The fixture tests assert both the raw token and `serde_json::to_string(&state)` for every variant; `from_token("Pending")`, `from_token("\"pending\"")`, and `from_token("unknown")` return `None`. Existing persisted-row compatibility is exercised by `tool_program_m013_notifications_sqlite::c1_state_column_is_raw_text_not_json_quoted`, `c1_state_transitions_use_raw_tokens`, and `c1_record_notification_writes_raw_state`, plus the job SQLite raw `SELECT state` checks in the family. Old rows require no rewrite because columns still hold raw tokens and `record_json` still serializes the enum with the same snake_case name.

Service policy fixture: job `JobNotificationPolicy::default()` serializes four keys (three shared bounds plus `max_summary_chars`); tool `NotificationPolicy::default()` serializes three keys and contains no `max_summary_chars`. Both default bound triples equal `NotificationQueueBounds::default()`.

### Public alias disposition

| Public name | Disposition | Compatibility impact |
|---|---|---|
| `JobNotificationState` | `pub type` alias to `NotificationQueueState` | Same variants, traits, and serde names; existing signatures and callers compile unchanged |
| `NotificationState` | `pub type` alias to `NotificationQueueState` | Same variants, traits, and serde names; existing signatures and callers compile unchanged |
| `job_notification_state_to_str` | Retained public function, now delegates to `as_str()` | Signature unchanged; same six outputs |
| `notification_state_to_str` | Retained public function, now delegates to `as_str()` | Signature unchanged; same six outputs |
| `job_notification_state_from_str` | Retained private helper, now delegates to `from_token()` | Same accepted tokens and rejection set |
| `NotificationQueueState`, `NotificationQueueBounds`, `NotificationLeaseTransition` | New additive public exports in `codegg_core::notification_state` | No existing name changed or removed; no authority granted |
| `JobNotificationPolicy`, `NotificationPolicy` | Public fields, serde shape, and defaults retained | Only the shared default numbers are sourced from `NotificationQueueBounds` |

### Deliberately separate adapter mechanics

- Record models, table names, SQL strings, CAS predicates, and persistence/upsert statements stay in each service; the shared helper has no database ownership, locks, or async code.
- Session-bound enforcement loops, expiry scans, restart loading/recovery/reconciliation, and in-memory fallback paths stay separate because their record shapes and lifecycle authorities differ.
- Delivery content, summary truncation, result classification, injection id/key handling, job continuation/held-terminal/lease logic, and presentation routing stay separate.
- Authorization and session-owner checks stay in each service; the shared state type cannot route, claim, or deliver across sessions.

## 4. Verification executed

### Commands run

```bash
cargo check -q -p codegg-core -p codegg --lib
cargo fmt --all -- --check
cargo test -q -p codegg-core --lib notification_state::
cargo test -q -p codegg --lib scheduler::job_notifications
cargo test -q -p codegg --lib scheduler::tool_program_notifications
cargo test -q -p codegg --lib notification
cargo test -q --test scheduler_jobs -- job_notification
cargo test -q --test tool_programs -- tool_program_m013_notifications_sqlite
scripts/verify.sh quick
python3 scripts/check_comment_budget.py --bank
python3 scripts/check_comment_budget.py
python3 scripts/check_test_portfolio.py --bank --reason "M003 adds durable claimed/delivered restart and expiry reconstruction tests for both notification queues"
python3 scripts/check_test_portfolio.py
python3 scripts/audit_legibility.py --check
python3 scripts/check_planning_corpus_authority.py
python3 scripts/check_doc_budget.py
python3 scripts/check_first_party_skills.py
scripts/check-core-boundary.sh
python3 scripts/measure_overview_counts.py
python3 scripts/measure_test_portfolio.py
```

### Results

| Command | Result |
|---|---|
| `cargo check -q -p codegg-core -p codegg --lib` | exit 0 (pre-existing warnings only; no errors) |
| `cargo fmt --all -- --check` | exit 0 |
| `cargo test -q -p codegg-core --lib notification_state::` | 3 passed, 0 failed |
| `cargo test -q -p codegg --lib scheduler::job_notifications` | 15 passed, 0 failed |
| `cargo test -q -p codegg --lib scheduler::tool_program_notifications` | 14 passed, 0 failed |
| `cargo test -q -p codegg --lib notification` | 58 passed, 0 failed (5,520 filtered) |
| `cargo test -q --test scheduler_jobs -- job_notification` | 15 passed, 0 failed (360 filtered) |
| `cargo test -q --test tool_programs -- tool_program_m013_notifications_sqlite` | 15 passed, 0 failed (957 filtered) |
| `scripts/verify.sh quick` | passed (read-only guards, generated-asset checks, workspace type-check) |
| `python3 scripts/check_comment_budget.py --bank` / `check_comment_budget.py` | banked 1,643 files, 144,066 comment lines, 1,288,502 words, ratio 0.1244; guard passed |
| `python3 scripts/check_test_portfolio.py --bank --reason ...` | ceiling 19,618 → 19,634 (+16 tests); guard passed; measured tree 19,634 (tests 4,072 · src 5,698 · crates 9,864) |
| `python3 scripts/audit_legibility.py --check` | OK; every gated metric at or under ceiling |
| `python3 scripts/check_planning_corpus_authority.py` | passed |
| `python3 scripts/check_doc_budget.py` | OK (AGENTS.md 25,186 bytes; 28/28 skills indexed) |
| `python3 scripts/check_first_party_skills.py` | passed |
| `scripts/check-core-boundary.sh` | passed |
| `python3 scripts/measure_overview_counts.py` | `codegg-core` modules **65** (from 64); guard rows unchanged 141 / 121; storage layout version 105; integration test files 307 |
| `python3 scripts/measure_test_portfolio.py` | total 19,634; tests 4,072 · src 5,698 · crates 9,864; 0 unattributed |

Skipped scope, recorded honestly: `scripts/verify.sh scoped` (a `codegg-core` change widens to every transitive dependent surface; workorder 3 requires quick local iteration and forbids `scripts/verify.sh full`), the full `cargo test -p codegg --lib` and `cargo test -p codegg-core --lib` sweeps (focused filters, both affected integration families, and the quick gate were used instead), and hosted CI/push (local-only rule). The plan's verification commands were run with verified family/member filters; no full or scoped gate is claimed.

## 5. Invariant review

- **Distinct identity and ownership.** Job notices/subscriptions and Tool Program notification records keep separate structs, IDs, tables, caches, indexes, delivery content, parent/session association, and table ownership; only the six state names, three default bounds, and pure transition arithmetic are shared.
- **Persisted compatibility.** SQL state tokens and serde JSON names are unchanged for all six states; `from_token` rejects quoted, capitalized, and unknown values; old rows are read without rewrite; no schema or record field changed.
- **Bounds and transitions.** Default bounds remain 16 pending, 300_000 ms lease, 8_192 payload bytes; job summary bound remains 2_048 and job continuation stays separate; lease computation still saturates; `Claimed`, `Delivered`, `Pending`, `Expired`, `Suppressed`, and `Failed` preserve their pre-change field rules.
- **CAS and idempotency.** Each service still executes a single conditional `UPDATE` with `WHERE id = ? AND state = ?from`; `rows_affected > 0` is the only success signal; duplicate terminal records keep the same identity/digest; duplicate claim and acknowledge return false.
- **Failure honesty.** SQL/storage/serialization errors propagate as `Err`; cache effects are applied only after the durable CAS reports a changed row; the in-memory fallback retains its pre-change check-then-persist behavior.
- **Restart and terminal semantics.** Fresh services reconstruct pending, claimed, delivered, and expired records from SQLite; delivered notices are not pending, not claimable, and not acknowledged twice; expired claims are terminal and cannot be claimed again.
- **Presentation boundary.** `src/core/notification.rs` and all delivery/routing surfaces are untouched; no cross-session delivery or continuation authority moved into the shared module.
- **Dependency boundary.** `codegg_core::notification_state` only uses `serde` and standard Rust arithmetic; `scripts/check-core-boundary.sh` passes and no manifest changed.

Stop conditions were checked: neither service required a changed transition to fit the shared state set, database ownership/transactions/table shape/persisted text did not change, public aliases preserve type identity and serde names, no existing test contradicted the source contract, and scope did not expand into presentation notifications or cross-session delivery.

## 6. Failure and recovery review

- **Duplicate delivery and idempotency.** New job `sqlite_two_services_simultaneous_claim_has_one_winner_and_ack_is_idempotent` and tool `parity_simultaneous_claims_have_one_winner_and_duplicate_ack_is_idempotent` both observe exactly one winner from two racing claimers (`wins == 1`); duplicate acknowledge on the winner and first acknowledge from the loser both return false; the durable row ends delivered with `claim_owner` NULL and `delivered_at` set. Existing job `duplicate_terminal_events_are_idempotent` and tool `idempotent_record` remain green.
- **Contention and resource release.** Both services retain their own `tokio::sync::RwLock` cache guards and SQLite CAS authority; the shared helper runs synchronously after the CAS result (or under the fallback write lock) without adding awaits, locks, or transaction ordering changes. Existing job `two_concurrent_claimants_only_one_wins` and tool `c5_two_independent_services_share_database` supplement the two new SQLite race tests.
- **Stale generation or lease.** Job `sqlite_stale_claim_expires_terminally` and tool `parity_stale_claim_expires_terminally_and_lease_is_persisted` persist `claimed` with owner and lease deadline, expire after the configured age, assert raw `expired` state, then reconstruct through a fresh service that sees `Expired` and rejects re-claim. Existing in-memory stale-claim tests for both services also pass.
- **Daemon/service restart.** New job `sqlite_claimed_and_delivered_state_survive_restart_without_recreation` and tool `parity_claimed_and_delivered_state_survive_restart_without_recreation` claim on one service, reconstruct `Claimed` with owner/lease on a fresh service, acknowledge through that fresh service, then reconstruct `Delivered` with `delivered_at` set, empty `pending_for_session`, and failed re-claim/re-acknowledge. Existing job `sqlite_persistence_survives_service_restart` and tool `c13_notification_state_survives_service_restart`, `c13_delivered_state_survives_restart`, `c13_pending_notification_claimable_after_restart`, `c13_injection_reservation_survives_restart`, and `c13_durable_append_survives_restart` cover pending, claimed, delivered, injection reservation, and durable append without re-injection.
- **Partial persistence failure.** The SQL CAS is the authority: on SQL error the function returns `Err` before updating the cache; on `rows_affected == 0` the cache is left untouched; fallback in-memory mutation followed by persist error remains the existing path. Tool `c4_sql_error_propagates_as_err` passes.
- **Malformed or unauthorized input.** Job `empty_session_subscription_is_rejected` and tool `parity_empty_session_notification_is_rejected_before_persistence` reject an empty session connection with a storage error and no persisted row; existing job `forged_session_and_second_principal_denied_without_leakage`, `cross_session_mismatch_fails_closed`, and `owner_check_rejects_guessed_job` pass; unknown or JSON-quoted state tokens are rejected by `from_token`.
- **Bounded behavior.** Default bounds remain 16 pending, 300_000 ms lease, 8_192 payload bytes; tool `parity_session_bound_suppresses_oldest_durably` suppresses the oldest of three pending records at cap two and verifies the durable `suppressed` row and remaining pending list; job `output_overflow_is_bounded` and `stale_claim_expires_terminally_and_session_bound_suppresses_oldest` pass.
- **Cancellation.** The shared transition is synchronous and adds no cancellation point; service await points and CAS/persistence ordering are unchanged. A deterministic mid-commit cancellation test was not added; this is recorded in §10.

## 7. Migration and compatibility review

No schema migration was added or required. No table name, column, row format, storage layout version (measured 105, unchanged), protocol DTO, wire payload, configuration key, or public function signature changed. `job_notification` and `tool_program_notification` rows continue to store raw state tokens exactly as before, and `record_json` continues to serialize the same six snake_case names. `JobNotificationState` and `NotificationState` remain usable as public Rust names through type aliases with identical variants, traits, and serde behavior. Rollback is a source revert of commit `6ead16599` with no data migration; no legacy path was removed or altered.

## 8. Security review

Authorization and session validation remain in each service and were not edited: job subscription ownership/cross-session checks and owner guard still fail closed, and Tool Program record/session validation still rejects empty or unauthorized associations before persistence. The new negative tests prove empty-session notices leave no row in SQLite. `NotificationQueueState::from_token` accepts only the six exact lowercase tokens and rejects quoted, capitalized, or unknown input. The shared module contains no I/O, database handle, routing, delivery fanout, or continuation authority, so it cannot grant cross-session delivery or bypass per-service checks. No secret handling, logging, redaction, or payload bound changed.

## 9. Documentation and operations

- `crates/codegg-core/src/notification_state.rs` documents the shared primitive, persisted tokens, lease arithmetic, variant semantics, and the no-database/no-policy boundary.
- `src/scheduler/job_notifications.rs` and `src/scheduler/tool_program_notifications.rs` module docs state the shared state/lease primitive and each service's retained record/table/SQL/lifecycle ownership; public alias and conversion docs describe persisted compatibility.
- `architecture/overview.md`: re-measured with `python3 scripts/measure_overview_counts.py` and `python3 scripts/measure_test_portfolio.py`; *`codegg-core` modules* moved 64 → **65** and *Test functions* moved to **19,634** (`tests/` 4,072 · `src/` 5,698 · `crates/` 9,864); appended a dated 2026-12-18 (maintainability M003) source verification entry and left earlier entries unchanged.
- `docs/comment-budget.toml` was banked only with `python3 scripts/check_comment_budget.py --bank`; `docs/test-portfolio.toml` was banked only with `python3 scripts/check_test_portfolio.py --bank --reason ...`.
- No user-facing guide, architecture contract, ADR, or skill changed: durable ownership, tables, persisted tokens, and operator behavior are unchanged; the planning, legibility, documentation-budget, skill, and comment/test guards pass.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | Pre-existing durable `retry_count` gap: both services' SQL CAS paths update state/owner/lease/delivered_at (and injection fields) in `record_json` but do not persist the in-memory `retry_count` increment, so a restarted service reads `0` after a claim. This was observed while adding restart tests and was not changed by M003. | After restart, the informational retry counter under-reports claims that happened before restart; claim/lease/ack authority is unaffected. | Decide separately whether to persist the counter; any fix touches persisted record semantics and needs its own scoped change and tests. Do not fold it into M003. |
| low | `scripts/verify.sh scoped`, the full `cargo test -p codegg --lib` and `cargo test -p codegg-core --lib` sweeps, hosted CI, and `scripts/verify.sh full` were not run in this local iteration. | Residual cross-suite regression risk is bounded by focused unit tests, both affected integration families, and the quick gate; no full-gate claim is made. | Run the pre-merge scoped/CI gate before merge; workorder 3 forbids local full and push. |
| low | No deterministic mid-commit cancellation test was added; cancellation behavior was reviewed by inspection. | The shared helper adds no await/cancellation point and service persistence ordering is unchanged, so cancellation semantics are bounded by existing code, but cancellation mid-CAS is not directly exercised by a new test. | Add a deterministic cancellation test only if the service commit path or its await ordering changes; current evidence is inspection plus unchanged failure-path tests. |

## 11. Roadmap disposition

M003 is closed. M001 and M002 are already closed. M004 (TUI list painter and facade consolidation), M005 (CLI decomposition and TUI hygiene), and M006 (dialog type single-source map) remain ready for handoff; the roadmap records no hard code dependency on M003 and no downstream plan was promoted or unblocked by this closure. All six milestones must still be closed before the maintainability roadmap completion definition is met.

## 12. Registry updates

- `plans/registry.md` — maintainability roadmap row updated to show M001, M002, and M003 closed 2026-12-18 (M003 implementation `6ead16599`) and M004–M006 ready for handoff; M003 implementation row marked closed 2026-12-18 with closure link; dated changelog entry appended under Source verification.
- `plans/subsystems/maintainability-quality-corrective-addendum.md` — milestone status table row 3 changed to closed 2026-12-18 with closure record link and implementation commit; dated source verification entry appended; M004–M006 remain ready for handoff.
- `plans/implementation/maintainability-quality-corrective/003-durable-notification-lease-state-core.md` — status updated to `implemented 2026-12-18 — closure plans/closure/maintainability-quality-corrective/003-status.md`.

## Source verification

2026-12-18 — verified at implementation commit `6ead16599` against implementation baseline `2bb4b6857` and review baseline `b8cb8e4d6` by inspecting `crates/codegg-core/src/notification_state.rs`, `crates/codegg-core/src/lib.rs`, `src/scheduler/job_notifications.rs`, `src/scheduler/tool_program_notifications.rs`, `src/core/notification.rs` (untouched), `tests/scheduler_jobs/job_notification_m001_contract.inc`, `tests/tool_programs/tool_program_m013_notifications_sqlite.inc`, `architecture/overview.md`, `docs/comment-budget.toml`, and `docs/test-portfolio.toml`, and by running the focused unit/integration commands, `scripts/verify.sh quick`, `scripts/check-core-boundary.sh`, `cargo fmt --all -- --check`, and the planning/legibility/document/skill/comment/test-portfolio guards listed in §4. The pre-existing `retry_count` restart discrepancy was observed in the initial restart-test run and is recorded in §10.
