# Harness Usability and Provider Resilience Milestone 013 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/013-pre-output-stream-error-retry.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Repository baseline reviewed: `work/workorder2-20261215` at `f6efc7fbd`.
Implementation commit: `f3c09ff4d` — fix(provider): retry canonical pre-output stream error as transient (M013).
Binary built from clean `f3c09ff4d`: sha256
`d1bac87ac4252fa60690899c08e4d97c16644459f3ff598c7a039009a4b2f7c5`.

## 1. Executive finding

Milestone 013 is closed. A canonical upstream stream `error` event decoded before visible output is
now mapped to transient `ProviderError::Stream` (`error_class=stream_interrupted`) instead of a
permanent `Api("provider_stream", ...)`, so `stream_with_retry_inner` retries it on the same
provider/model within the configured attempt bound. Visible-output failures still supersede without
replay, and framing/decoding, malformed arguments, invalid tool-call state, incomplete-stream and
post-terminal errors remain permanent. Focused tests passed and the clean WP B attempt 4 at
`f3c09ff4d` passed all checks.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Canonical stream error maps to retryable stream failure | `crates/codegg-providers/src/wire.rs::push_event` returns `ProviderError::Stream("provider stream reported an error")` for `CanonicalEventType::Error`; test `canonical_provider_error_event_is_a_retryable_stream_failure` uses the `chat_provider_error` vector and asserts `is_retryable()` and `error_class() == "stream_interrupted"` | pass | Focused wire test passed |
| Pre-output retry within attempt bound on same provider/model | `src/agent/provider_turn.rs::stream_with_retry_inner`; test `pre_output_stream_error_is_retried_within_attempt_bound` (failure then success, two calls, recovered text event) | pass | Focused provider-turn test passed |
| Visible output still supersedes without replay | Existing `visible_output_failure_is_not_retried` test passed | pass | No replay after visible output |
| Other `provider_stream` failures stay permanent | `upstream_provider_error_and_eof_vectors_remain_failures` passed; framing/decoding, malformed arguments, invalid tool-call state, incomplete and post-terminal errors unchanged; permanent `Api("provider_stream", ...)` title/focus fixtures unchanged | pass | Narrow mapping change only |
| Retry bounds and caller chains unchanged | Existing `retry_attempts_bound_provider_calls` and provider-turn retry tests passed | pass | Default 3, ceiling 8, chain can narrow |
| Contract docs and guards | `architecture/provider.md` retry taxonomy + dated source verification; `.opencode/skills/provider-auth/SKILL.md` rule 14 + dated verification, trimmed within skill byte budget; provider/skill/comment/test/doc/planning guards and `scripts/verify.sh quick` passed | pass | Test portfolio banked to 19,548 |
| Clean live WP B acceptance at the feature head | Receipt `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-b-subagent/` at clean `f3c09ff4d` (binary sha256 `d1bac87a…`) | pass | No retry was needed live in attempt 4 (all provider attempts succeeded first try); retry path proven by focused tests |

## 3. Production implementation evidence

- `crates/codegg-providers/src/wire.rs::push_event`: `CanonicalEventType::Error` now returns
  `ProviderError::Stream("provider stream reported an error".to_string())`; every other
  `provider_stream` `Api` error remains unchanged.
- `crates/codegg-providers/src/wire.rs` test module: added
  `canonical_provider_error_event_is_a_retryable_stream_failure`.
- `src/agent/provider_turn.rs` test module: added
  `pre_output_stream_error_is_retried_within_attempt_bound`.
- `architecture/provider.md`: retry taxonomy entry describing the canonical error mapping and
  unchanged permanent boundaries, plus dated 2026-12-17 source verification.
- `.opencode/skills/provider-auth/SKILL.md`: hard rule 14 and source verification, with in-skill
  trimming so the first-party skill corpus stays within `docs/skill-budget.toml`.
- `docs/test-portfolio.toml`: banked by
  `python3 scripts/check_test_portfolio.py --bank --reason "M013 adds focused wire stream-error and provider-turn pre-output retry tests"`
  from 19,546 to 19,548.

## 4. Verification executed

### Commands run

```bash
cargo fmt --all -- --check
cargo test -p codegg-providers --lib --locked -- wire::tests::canonical_provider_error_event_is_a_retryable_stream_failure wire::tests::upstream_provider_error_and_eof_vectors_remain_failures -- --exact
cargo test -p codegg --lib --locked -- agent::provider_turn::tests::pre_output_stream_error_is_retried_within_attempt_bound --exact
cargo test -p codegg --lib --locked -- agent::provider_turn::tests::visible_output_failure_is_not_retried agent::provider_turn::tests::retry_attempts_bound_provider_calls --exact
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

### Results

- Wire tests: 2 passed, 0 failed. Provider-turn new test: 1 passed, 0 failed. Existing visible-output
  and retry-bound tests: 2 passed, 0 failed.
- Guards listed above: all passed. `scripts/verify.sh quick`: passed.
- `cargo build --bin codegg --locked`: pass; clean tree at `f3c09ff4d`; binary sha256
  `d1bac87ac4252fa60690899c08e4d97c16644459f3ff598c7a039009a4b2f7c5`.
- WP B attempt 4 live receipt at clean `f3c09ff4d` passed all checks: 4 completed admissions,
  worker/replacement outputs, slow child cancelled, all three notices delivered and injected,
  13 task calls across all six actions, 30 `ok` ledger rows, model
  `deepseek/deepseek-v4.1-flash` and effort `max`, zero timeout/stop log lines,
  `LEAK_FILES=none`.
- Preserved failed predecessor: `wp-b-subagent-attempt3-failed` (Plan 012 child fix confirmed live;
  parent attempt `45ab982a` failed pre-output with permanent `provider_stream`).

## 5. Invariant review

- The visible-output gate is untouched: any failure after visible output supersedes without replay
  and no abandoned tool call executes.
- Retries remain attempt-bounded and stay on the selected provider/model; no failover, backoff,
  persisted retry state or wire/storage schema change was introduced.
- Only `CanonicalEventType::Error` changed classification; all other `provider_stream` failures
  remain permanent and their tests remain green.
- Error text contains no URLs, credentials or key material.

## 6. Failure and recovery review

If retries are available, a pre-output stream error is retried until the configured attempt bound is
exhausted; the final failure surfaces as `provider error: stream error: provider stream reported an
error` with `error_class=stream_interrupted`. After visible output the attempt is superseded.
Cancellation or restart stops before the next attempt; no retry state is persisted. In WP B attempt
4 the provider path succeeded on first attempts, so the retry branch was not exercised live; the
focused provider-turn test exercises failure-then-success on the same provider/model. Attempt 3's
preserved provider log and database rows demonstrate the original permanent-classification defect.

## 7. Migration and compatibility review

No database, wire, protocol or configuration migration. The observable change is the error variant
and class for a canonical upstream `error` event; compatible tests and error rendering continue to
work, and permanent `provider_stream` `Api` errors keep their existing shape.

## 8. Security review

No credential path, request URL logging or error rendering surface was added. The live rerun kept
runtime-only key extraction, masked `/connect` entry, isolated HOME/daemon roots and the key-leak
audit over receipt and isolated state; `LEAK_FILES=none`. Only `deepseek/deepseek-v4.1-flash` was
used.

## 9. Documentation and operations

- `architecture/provider.md` retry taxonomy and dated source verification updated.
- `.opencode/skills/provider-auth/SKILL.md` rule 14 and source verification updated, trimmed inside
  the skill to stay under the corpus byte ceiling.
- `plans/registry.md` and roadmap status rows mark M013 closed with this record.
- Plan 013 plan header updated to closed; preserved attempt 3 receipt unchanged.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| info | WP B attempt 4 did not hit a live stream error, so retry success is proven by unit test rather than a live failed-then-recovered turn. | No product gap; expected when upstream succeeds. | None; recorded honestly. |

## 11. Roadmap disposition

Milestone 013 is complete and closed. Plan 009 remains active with WP A, WP B and WP D passed; WP C
(exact `agentfindings` prompt iterations) is next.

## 12. Registry updates

- Registry subsystem row updated to M013 closed while M009 remains active.
- Implementation-plan row M013 marked closed with this closure record.
- Roadmap milestone status table row 013 marked closed with this record.

## Source verification

Verified 2026-12-17 against the clean candidate tree at `f3c09ff4d`, the focused wire/provider-turn
tests and guards listed in §4, the preserved WP B attempt 3 receipt, and the clean WP B attempt 4
receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-b-subagent/`.
