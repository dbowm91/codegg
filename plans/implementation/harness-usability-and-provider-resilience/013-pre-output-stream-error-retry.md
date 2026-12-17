# Harness Usability and Provider Resilience Milestone 013 — Pre-output canonical stream error retry

Status: active

Closure record: pending — `plans/closure/harness-usability-and-provider-resilience/013-status.md` (to be written after clean WP B evidence)

Repository baseline: `work/workorder2-20261215` at `f6efc7fbd`

Source roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/000-long-term-specification.md#30-completion-criteria`

Applicable ADRs:

- `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`

Original plans and closures:

- `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
- `plans/implementation/harness-usability-and-provider-resilience/005-slow-provider-resilience.md`
- `plans/implementation/harness-usability-and-provider-resilience/012-delegated-child-approval-inheritance-and-human-channel.md`

Primary class: invariant

## 1. Objective

Treat a canonical upstream stream `error` event received before any visible output as a transient
`ProviderError::Stream` interruption retried within the configured attempt bound, while keeping
every other `provider_stream` failure permanent and preserving the visible-output no-replay gate.

## 2. Why this corrective is ready

Plan 009 WP B attempt 3 ran at clean `f6efc7fbd` (binary sha256
`f1f786c6c02463281d792696a434180fe88c018045a89e535c8d4b7d36f257`) and confirmed Plan 012's
delegated-child approval fix: the slow child's `bash` command started without a
`PermissionPending` wait. The parent orchestrator's next provider attempt (`attempt_id`
`45ab982a`, chain `ebb04a23-2288-4178-b6c9-b3fe8f1d60ae`) delivered zero chat events, then failed
at 00:00:50.812Z with `provider attempt failed terminally ... error_class=api retryable=false` and
`provider error: api error: provider_stream: provider stream reported an error`. The turn failed,
the scheduler cancelled the slow child, and the driver stopped before final analysis. The preserved
receipt is
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-b-subagent-attempt3-failed/`.

The source shows the gap: `crates/codegg-providers/src/wire.rs::push_event` maps
`CanonicalEventType::Error` to `ProviderError::api("provider_stream", "provider stream reported an
error")`, whose unknown code is classified `Permanent` by
`ProviderError::retry_disposition`. No visible output existed, so ADR-0095's pre-output retry
budget could have retried the same provider/model but never received the chance. `ProviderError::Stream`
already classifies as `Transient` (`error_class = stream_interrupted`) and surfaces the same
upstream error text.

## 3. Current implementation evidence

- `crates/codegg-providers/src/wire.rs::push_event` returns
  `ProviderError::api("provider_stream", "provider stream reported an error")` for
  `CanonicalEventType::Error`, which is before the accumulator branch for that event type.
- `crates/codegg-providers/src/error.rs::ProviderError::retry_disposition` marks `Stream(_)`
  `Transient`, and only numeric 5xx/408/425/429 or matching message text makes an `Api` error
  transient; the non-numeric `provider_stream` code is `Permanent`.
- `src/agent/provider_turn.rs::stream_with_retry_inner` retries only `RetryDisposition::Transient`
  attempts; the visible-output gate always supersedes instead of replaying, and retries stay on the
  selected provider/model within `effective_max` attempts.
- Other `provider_stream` sites (framing/decoding, malformed framing at EOF, incomplete stream,
  invalid tool-call state, malformed tool arguments, and post-terminal error/incomplete events)
  describe permanent protocol failures and must stay permanent.

## 4. Invariants that must not regress

- A failure after any visible output is never replayed; the attempt is superseded with the existing
  typed interruption and no abandoned tool call executes.
- Retries remain attempt-bounded (`retry_attempts`, narrowed by any caller chain, default 3,
  ceiling 8) and never cross providers or change the selected model.
- Only `CanonicalEventType::Error` becomes `ProviderError::Stream`. Framing/decoding failures,
  malformed tool arguments, invalid tool-call accumulator state, incomplete/finish failures and
  errors after terminal completion remain permanent `Api("provider_stream", ...)`.
- The wire/storage/protocol schema is unchanged; no new retry state, UI, or credential path is
  added, and no secret-bearing value enters error text or logs.
- Existing title/focus test helpers that construct `ProviderError::api("provider_stream", ...)`
  remain valid permanent-error fixtures.

## 5. Scope

### In scope

- Map `CanonicalEventType::Error` in `wire.rs::push_event` to
  `ProviderError::Stream("provider stream reported an error".to_string())`.
- Focused wire and provider-turn tests proving retryability, error class, retry within bound, and
  unchanged permanent failures.
- `architecture/provider.md` and `.opencode/skills/provider-auth/SKILL.md` contract updates with
  matching dated source verification; skill trimmed within its own byte budget.
- Plan 013 registration, rebuild and clean WP B attempt 4 rerun at the committed feature head.

### Explicitly out of scope

- Reclassifying any other `provider_stream` failure as transient.
- Provider failover, a new retry scheduler, backoff changes, or post-output replay.
- Changing the visible-output gate or durable session schema.
- Running WP C or closing Plan 009/012 here.

## 6. Required production changes

- `crates/codegg-providers/src/wire.rs::push_event`: return
  `ProviderError::Stream("provider stream reported an error".to_string())` for
  `CanonicalEventType::Error`.
- `crates/codegg-providers/src/wire.rs` tests: add
  `canonical_provider_error_event_is_a_retryable_stream_failure` using the
  `chat_provider_error` conformance vector, asserting `ProviderError::Stream`, `is_retryable()`,
  and `error_class() == "stream_interrupted"`.
- `src/agent/provider_turn.rs` tests: add
  `pre_output_stream_error_is_retried_within_attempt_bound` using a failure then success script on
  the same `TimedProvider`, asserting two calls and the recovered text event.
- `architecture/provider.md` retry taxonomy and skill rule 14: document the canonical error
  mapping and unchanged permanent boundaries.

## 7. Ordered work packages

### Work package A — Canonical error retry mapping and wire test

Intent: a canonical upstream stream error before visible output is classified transient.

Required changes: `push_event` mapping and conformance-vector test.

Acceptance evidence: `canonical_provider_error_event_is_a_retryable_stream_failure` and
`upstream_provider_error_and_eof_vectors_remain_failures` pass.

### Work package B — Provider-turn retry proof

Intent: prove the attempt loop retries a pre-output stream error on the selected provider/model
within its bound.

Required changes: `pre_output_stream_error_is_retried_within_attempt_bound`.

Acceptance evidence: the focused provider-turn test and existing visible-output/permanent-error
tests pass.

### Work package C — Documentation, guards, commit, rebuild and live WP B rerun

Intent: record the contract, commit it, rebuild and run Plan 009 WP B attempt 4 at the clean
committed feature head.

Acceptance evidence: provider/skill guards, comment/test/planning guards and
`scripts/verify.sh quick` pass; the rebuilt binary runs the isolated WP B attempt 4 receipt with
subagent output, delivered notices, supervision evidence, zero wall-clock/budget stops and key-leak
audit clean.

## 8. Failure, cancellation, restart, and contention semantics

With retries available, a pre-output stream error is retried on the same provider/model until the
attempt bound is exhausted; the final failure surfaces as
`provider error: stream error: provider stream reported an error` with `error_class` 
`stream_interrupted`. If visible output preceded the error, the existing supersession path runs and
the stream error is never replayed. Cancellation, restarts and scheduler contention are unchanged:
no retry state is persisted, and a cancelled turn stops before the next attempt.

## 9. Compatibility and migration

No database, wire, protocol or configuration schema migration. The observable change is the
`ProviderError` variant and error class for a canonical upstream `error` event (`Api` permanent to
`Stream` transient); error text remains secret-safe and descriptive. Permanent `provider_stream`
`Api` errors keep their existing code, class, and tests.

## 10. Required tests

### Focused unit tests

- `crates/codegg-providers/src/wire.rs::tests::canonical_provider_error_event_is_a_retryable_stream_failure`.
- `src/agent/provider_turn.rs::tests::pre_output_stream_error_is_retried_within_attempt_bound`.

### Integration tests

- Plan 009 WP B isolated `tui-test` driver rerun at the committed feature head (attempt 4),
  preserving the failed attempt 3 receipt.

### Contention and cancellation tests

- Existing visible-output supersession test (`visible_output_failure_is_not_retried`), retry-bound
  and caller-chain tests remain green; the live WP B driver re-exercises slow-child supervision and
  cancellation paths.

### Security and negative tests

- Existing upstream provider error and EOF conformance test confirms other stream failures remain
  failures; permanent `provider_stream` tests remain unchanged; the live rerun repeats the Plan 009
  key-leak audit.

## 11. Required verification commands

```bash
cargo fmt --all -- --check
cargo test -p codegg-providers --lib --locked -- wire::tests::canonical_provider_error_event_is_a_retryable_stream_failure --exact
cargo test -p codegg-providers --lib --locked -- wire::tests::upstream_provider_error_and_eof_vectors_remain_failures --exact
cargo test -p codegg --lib --locked -- agent::provider_turn::tests::pre_output_stream_error_is_retried_within_attempt_bound --exact
cargo test -p codegg --lib --locked -- agent::provider_turn::tests::visible_output_failure_is_not_retried --exact
cargo test -p codegg --lib --locked -- agent::provider_turn::tests::retry_attempts_bound_provider_calls --exact
python3 scripts/check_provider_resilience_ownership.py
python3 scripts/check_provider_wire_boundary.py
python3 scripts/check_provider_qualification.py
python3 scripts/check_first_party_skills.py
python3 scripts/check_comment_budget.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
python3 scripts/check_doc_budget.py
python3 scripts/check_planning_corpus_authority.py
python3 scripts/check_plan_corpus_read_authority.py
scripts/verify.sh quick
cargo build --bin codegg --locked
```

Do not run `scripts/verify.sh full` per the work order. Do not claim commands not actually run.

## 12. Documentation updates

- `architecture/provider.md`: canonical stream-error mapping in the retry taxonomy plus dated
  source verification.
- `.opencode/skills/provider-auth/SKILL.md`: hard rule 14, matching source verification, and
  in-skill trimming to stay within the skill byte budget.
- `plans/registry.md` and
  `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: M013 registration,
  active status, then closure.
- `plans/closure/harness-usability-and-provider-resilience/013-status.md`: closure record with WP B
  attempt 4 evidence.

## 13. Acceptance criteria

- A canonical stream `error` event decodes to a retryable `ProviderError::Stream` with
  `error_class == "stream_interrupted"`.
- A pre-output stream error is retried on the same provider/model within the attempt bound and a
  subsequent success returns normally.
- Visible-output failures still supersede without replay; framing/decoding, malformed arguments,
  invalid tool-call state, incomplete-stream and post-terminal failures remain permanent.
- Plan 009 WP B attempt 4 passes on the rebuilt clean committed binary, including the delegated
  worker's `outputs/subagent-report.md`, `outputs/subagent-data.json`, slow-child replacement
  output, delivered notices and zero wall-clock/budget stops.

## 14. Stop conditions

- A fix would require replaying after visible output, changing provider/model on retry, or adding a
  new retry/state schema: stop and report.
- A guard fails because a manifest or skill byte budget would need hand-editing or weakening: stop
  and report rather than hand-editing it.
- Live OpenScale is unavailable or rejects the key: record external failure on the WP B rerun
  rather than substituting another provider/model.

## 15. Closure evidence required

Focused test output, provider/skill/comment/test/doc/planning guards, `scripts/verify.sh quick`
result, rebuilt binary identity at the committed feature head, fresh WP B attempt 4 live receipt
including subagent outputs, notices, supervision and key-leak audit, and the closure record. Preserve
the failed attempt 3 receipt unchanged.

## 16. Handoff notes

Candidate worktree is `/Users/davidbowman/projects/codegg/.worktrees/s007cand` on
`work/workorder2-20261215` at baseline `f6efc7fbd`. Preserve failed live receipts; never print or
commit the OpenScale key. Default shell cwd is a different worktree, so use absolute paths. Reuse
the attempt 3 driver with fresh isolated `target/w2p009b4` and `target/w2t009b4` roots and updated
binary provenance.

## Source verification

Verified 2026-12-17 against the candidate working tree at `f6efc7fbd` plus the Plan 013 changes:
`crates/codegg-providers/src/wire.rs::{push_event,SharedStreamDecoder}`,
`crates/codegg-providers/src/error.rs::{ProviderError::retry_disposition,ProviderError::error_class}`,
`src/agent/provider_turn.rs::stream_with_retry_inner`, the focused wire/provider-turn tests, and the
preserved WP B attempt 3 receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-b-subagent-attempt3-failed/`.
