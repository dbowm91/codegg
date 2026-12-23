# Harness Usability and Provider Resilience Milestone 005 — Closure Status

Status: closed 2026-12-16

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/005-slow-provider-resilience.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Repository baseline reviewed: `work/workorder2-20261215` at `a9818a64d` plus the uncommitted Milestone 005 changes.
Implementation commit: `9d945e8b4` — feat(providers): durable connection registration, OpenScale reasoning wire, slow-provider bounds (M005 + M010).
Corrective pass: `plans/closure/harness-usability-and-provider-resilience/010-status.md` (durable provider registration and OpenScale reasoning wire), whose live proof discharges this milestone work package C.

## 1. Executive finding

Milestone 005 is closed. Provider inference has no total wall-clock deadline; per-provider setup,
first-event and inter-event idle bounds default to 300 s / 300 s / 180 s and are configurable, with
a schema that rejects any total-deadline field and non-positive bounds. Retries are pre-output only,
attempt-bounded (default 3, maximum 8), honor `Retry-After` up to 60 s, use full-jitter backoff
capped at 30 s, never replay after visible output and never swap providers; unrelated operation
retry chains keep their 8-attempt/300 s hard ceiling. Cancellation returns promptly in setup,
first-event, streaming and backoff waits. The live isolated OpenScale proof required by work package C
completed one `deepseek/deepseek-v4.1-flash` request at `max` reasoning under default bounds with
ledger `outcome=ok`, one ledger row and a 53.9 s wall TTFS (52.4 s provider elapsed), zero timeout
log lines and no key leak.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Configurable per-provider bounds with long defaults and no total deadline | `crates/codegg-config/src/schema.rs`: `DEFAULT_PROVIDER_SETUP_TIMEOUT_MS` 300,000, `DEFAULT_PROVIDER_FIRST_EVENT_TIMEOUT_MS` 300,000, `DEFAULT_PROVIDER_IDLE_TIMEOUT_MS` 180,000, `DEFAULT_PROVIDER_RETRY_ATTEMPTS` 3, `MAX_PROVIDER_RETRY_ATTEMPTS` 8; `ProviderTimeoutPhases`, `ResolvedProviderTimeout`, `ProviderTimeout` (`Ms`, `Disabled`, `Phases`) and `resolve`; tests `phase_bounds_apply_long_defaults_and_legacy_shapes_remain_valid`, `phase_configuration_rejects_total_deadline_fields_and_non_positive_bounds` | pass | `deadline_ms` and other total-deadline fields are rejected; non-positive bounds and `retry_attempts` outside 1–8 are rejected; legacy integer and boolean shapes remain valid |
| Provider turns consume the resolved bounds and reset idle on each streamed event | `src/agent/provider_turn.rs` `provider_timeout_bounds`, `stream_idle_timeout`, `next_event_with_idle_timeout`; tests `resolved_bounds_follow_the_selected_provider_timeout_config`, `first_event_and_inter_event_bounds_reset_on_each_decoded_event`, `first_event_uses_first_event_bound_even_when_idle_bound_is_shorter`, `delayed_first_event_is_allowed_within_stream_idle_bound`, `default_first_event_bound_accepts_a_245_second_wait` | pass | Setup, first-event and idle are the only bounds; `disabled_timeout_has_no_inactivity_bound_and_cancels_during_setup` covers the disabled shape |
| Bounds expire only at the configured inactivity phase and retry only before output | `provider_turn.rs` tests `silent_stream_before_first_event_times_out_at_the_first_event_bound`, `silent_stream_after_first_event_times_out_at_the_idle_bound_without_retry`, `setup_timeout_uses_the_configured_bound_and_retries_before_output`, `a_silent_provider_stream_still_times_out` | pass | Idle expiry after visible output is not retried and reports the superseded interruption |
| Attempt-bounded pre-output retry without a wall-clock chain cap; operation chains unchanged | `crates/codegg-providers/src/retry.rs` `MAX_CHAIN_ATTEMPTS`, `MAX_CHAIN_DURATION`, `RetryContext::for_provider_inference`, `without_deadline`, `clear_deadline`, `for_operation`; `provider_turn.rs` `provider_inference_retry_chain_has_no_wall_clock_deadline`; `retry.rs` tests `provider_inference_chain_is_attempt_bounded_without_a_deadline`, `operation_chain_keeps_the_hard_ceiling_for_tool_retries`, `chain_clamps_to_hard_ceiling`; `provider_turn.rs` tests `retry_attempts_bound_provider_calls`, `expired_passed_chain_does_not_stop_provider_retry`, `caller_chain_attempts_still_narrow_provider_retries` | pass | `RetryContext::for_operation()` still resolves 6 attempts within 300 s for non-inference callers |
| Retry-After and full-jitter caps | `crates/codegg-providers/src/error.rs` `MAX_RETRY_AFTER_HINT` (60 s); `provider_turn.rs` `retry_delay` and `MAX_RETRY_DELAY` (30 s); tests `retry_delay_honors_retry_after_up_to_sixty_seconds`, `backoff_cap_grows_and_saturates_at_thirty_seconds`, `full_jitter_stays_within_bounds`, `retry_after_hint_is_honored_for_pre_output_rate_limits`, `retry_after_hint_above_sixty_seconds_is_capped` | pass | A larger provider hint is capped at 60 s |
| No replay after visible output, no provider swap, redacted terminal errors | `provider_turn.rs` visible-output gate; tests `visible_output_failure_is_not_retried`, `pre_output_transient_retry_keeps_selected_provider_and_model`, `non_provider_errors_are_permanent`, `terminal_provider_error_text_does_not_expose_url_credentials` | pass | Interrupted visible output returns superseded without a second request |
| Prompt cancellation in every wait phase with independent concurrent turns | `provider_turn.rs` tests `cancellation_during_first_event_wait_is_prompt`, `cancellation_during_active_streaming_is_prompt`, `cancellation_during_retry_backoff_prevents_another_attempt`, `concurrent_slow_turns_complete_with_independent_timers`, `cancelling_one_concurrent_turn_leaves_the_other_complete` | pass | Setup cancellation covered by `disabled_timeout_has_no_inactivity_bound_and_cancels_during_setup` |
| Live OpenScale max-reasoning call completes without timeout | Receipt `/Users/davidbowman/projects/screenshots/workorder2/receipts/005-slow-provider/` (`driver/run-005-slow-provider.sh`, `verdict.txt`, `timing.txt`, `provider-turn-log.txt`, `db/turn-request-ledger.txt`, `text/final.txt`, `screens/`, `key-leak-audit.txt`, `config-used.yaml`, `provenance.txt`) | pass | Default provider bounds (300000/300000/180000 ms, attempts 3); ledger effort `max`, outcome `ok`, one row; TTFS 53,927 ms wall / 52,409 ms provider elapsed; `timeout_log_lines=0`; `LEAK_FILES=none` |
| Documentation and guards match the contract | `architecture/provider.md`, `architecture/retry.md`, `architecture/config.md`, `architecture/error.md`, `architecture/agent.md`, `docs/configuration.md`, `docs/providers.md`, `codegg.example.jsonc` with dated 2026-12-16 Source verification; `check_provider_resilience_ownership.py`, `check_provider_wire_boundary.py` | pass | Commands and results in §4 |

## 3. Production implementation evidence

- `crates/codegg-config/src/schema.rs`: `ProviderTimeoutPhases`, `ResolvedProviderTimeout`,
  `ProviderTimeout`, `resolve`, positive-bound validation and the untagged legacy shapes;
  `Config.provider` entries carry the per-provider timeout.
- `src/agent/provider_turn.rs`: `provider_timeout_bounds` resolves the selected provider timeout or
  the defaults; `stream_once_inner` applies the setup, first-event and per-event idle bounds;
  `retry_delay` combines full jitter with the capped `Retry-After`; the retry loop stops on visible
  output and keeps the selected provider and model; cancellation is checked at each wait.
- `crates/codegg-providers/src/retry.rs`: `RetryContext::for_provider_inference`, `without_deadline`
  and `clear_deadline` remove the wall-clock chain cap for provider inference while `for_operation`
  retains `MAX_CHAIN_ATTEMPTS` and `MAX_CHAIN_DURATION`.
- `crates/codegg-providers/src/error.rs`: `MAX_RETRY_AFTER_HINT` caps provider `Retry-After` at 60 s.
- `src/agent/loop.rs`: provider turn invocation consumes the resolved timeout/retry configuration.
- Provider-path debug logs: `provider_stream_setup_started`, `provider_stream_setup_completed`,
  `provider_turn_event_received`, `provider_attempt succeeded`, `provider_attempt failed` and
  timeout warn events; the live receipt log contains zero timeout or attempt-failure lines.

## 4. Verification executed

### Commands run

```bash
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- provider_turn
CARGO_BUILD_JOBS=2 cargo test -p codegg-providers --lib --locked -- retry
CARGO_BUILD_JOBS=2 cargo test -p codegg-config --lib --locked -- timeout
python3 scripts/check_provider_resilience_ownership.py
python3 scripts/check_provider_wire_boundary.py
/Users/davidbowman/projects/screenshots/workorder2/receipts/005-slow-provider/driver/run-005-slow-provider.sh
```

### Results

- `provider_turn`: 42 passed, 0 failed.
- `retry`: 14 passed, 0 failed.
- `config timeout`: 5 passed, 0 failed.
- Both guards exited 0 with no findings.
- Live receipt: `verdict.txt` records `model_requested=deepseek/deepseek-v4.1-flash`,
  `model_ledger=deepseek/deepseek-v4.1-flash`, `reasoning_effort_ledger=max`, `ledger_outcome=ok`,
  `ledger_rows=1`, `final_text_observed=1`, `timeout_log_lines=0`, `key_leak_audit=LEAK_FILES=none`,
  `provider_timeout_config=defaults (300000/300000/180000, attempts=3)`.
- `timing.txt`: submitted 2026-12-16T08:53:39Z; provider stream setup started +1,518 ms and
  completed +11,714 ms (`setup_elapsed_ms=10195`); first `text_delta` at 2026-12-16T08:54:33.288Z
  with `elapsed_ms=52409`; wall TTFS 53,927 ms; final reply `17:22` observed 54,122 ms after
  submit; `timeout_log_lines=0`; `attempt_failed_log_lines=0`.
- `db/turn-request-ledger.txt`: single row
  `9066797a-6b88-4cad-8f7f-95f6ef43071b|1|0|deepseek/deepseek-v4.1-flash|max|ok|1797411220877`.
- `provider-turn-log.txt`: one attempt id `296fed6d`, setup started/completed, first `text_delta`,
  `finish`, and `provider attempt succeeded session_id=9066797a... provider=openscale-live
  model=deepseek/deepseek-v4.1-flash`.
- `key-leak-audit.txt`: `LEAK_FILES=none` over receipts, config, provenance and isolated state roots
  `target/w2p005-live/home` and `target/w2p005-live/daemon`.
- `config-validate.txt`: valid; `config-used.yaml` declares `connections.openscale-live` at
  `https://api.openscale.so/v1`, `model: "openscale/deepseek/deepseek-v4.1-flash"` and
  `model_profile["deepseek/deepseek-v4.1-flash"].default_reasoning_effort: max`.
- `provenance.txt`: HEAD `9d945e8b4`, clean status/diff sha `e3b0c442...`, binary sha `20025daa...`.
- One earlier live attempt was discarded as measurement-invalid because the expected reply token was
  present in the submitted prompt and matched the prompt echo; its artifacts and isolated roots were
  removed before this clean rerun. Its ledger also recorded `effort=max` and `outcome=ok`.

## 5. Invariant review

- No total inference deadline exists. Setup, first-event and idle are the only inactivity bounds;
  `MAX_PROVIDER_WAIT` is a 365-day safety horizon and no config shape accepts a total-deadline field.
- Retry never occurs after visible output; no provider fallback exists, and a transient pre-output
  retry keeps the selected provider and model.
- Cancellation aborts setup, queue/first-event waits, retry sleeps and active streams promptly;
  concurrent turns have independent timers.
- Attempt count bounds retries without a wall-time chain cap; `RetryContext::for_operation` and
  non-provider retry callers retain the 8-attempt/300 s hard ceiling.
- `Retry-After` is honored up to 60 s; backoff is full jitter capped at 30 s.

## 6. Failure and recovery review

Idle expiry produces a typed transient provider timeout; before output it is retried within the
attempt bound, after output it is superseded without replay; exhaustion surfaces a typed provider
error with attempt count. Retries stop on visible output. The disabled timeout shape removes
inactivity bounds while cancellation remains effective. Daemon restart aborts in-flight HTTP streams
as before and leaves durable turn state unchanged. The live run used one attempt and did not enter
the retry loop.

## 7. Migration and compatibility review

No storage migration. `ProviderTimeout` remains an untagged enum: legacy integer-millisecond and
boolean shapes still resolve, an object may omit any phase to inherit the defaults, and
`codegg.example.jsonc` and `docs/configuration.md` document the accepted shapes. Non-inference retry
contracts are unchanged.

## 8. Security review

Timeout and retry errors and logs contain no credentials; the live receipt audit found
`LEAK_FILES=none`. The OpenScale key stayed in the driver shell variable and isolated encrypted
credential store, entered through the masked TUI field, and was never echoed, logged or committed.
Provider URL credentials are not exposed in terminal error text
(`terminal_provider_error_text_does_not_expose_url_credentials`).

## 9. Documentation and operations

- `architecture/provider.md`: timeout phases, defaults, no total deadline, cancellation and retry
  policy; dated 2026-12-16 Source verification.
- `architecture/retry.md`: attempt-based pre-output retry, Retry-After cap and preserved operation
  chain semantics; dated 2026-12-16.
- `architecture/config.md`: `ProviderTimeout` accepted shapes and validation; dated 2026-12-16.
- `architecture/error.md`: `Retry-After` cap; dated 2026-12-16.
- `architecture/agent.md`: provider-turn timeout and retry policy; dated 2026-12-16.
- `docs/configuration.md` and `codegg.example.jsonc`: user-facing `provider.<id>.timeout` shapes,
  defaults and 1–8 attempts.
- `docs/providers.md`: slow-provider timeout and retry guidance; dated 2026-12-16.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | The TUI status line showed reasoning `default` during and after the live call while the ledger request effort was `max` (`text/final.txt` right column reads `deepseek/deepseek-v4… default`). | Display-only; the request reached the provider with `max` and the provider answered `ok`. | Milestone 008 truthful runtime model/reasoning display owns this; recorded in the Milestone 005/010 receipts, not blocking. |
| low | The live proof exercised one request under default bounds with a 53.9 s TTFS; a concurrent two-call queue wait approaching the 300 s first-event bound was not reproduced live. | The default bounds are proven for the observed call and unit-tested for long waits, but the worst-case queue wait remains unmeasured live. | Milestone 009 live acceptance exercises sustained OpenScale runs and records TTFS/queue behavior. |

## 11. Roadmap disposition

Milestone 005 is complete and closed. Its live proof was enabled by corrective Milestone 010,
which is closed with its own record and references this closure. Milestones 006, 007 and 008 remain
ready; Milestone 009 still depends on 003, 005, 006, 007 and 008, with 003 and 005 now closed.

## 12. Registry updates

- Registry subsystem row updated to M001–M005 closed, M006–M009 ready, with closures for M004,
  M005 and M010 recorded.
- Implementation-plan table rows M005 and M010 marked closed with their closure records.
- Roadmap milestone status table rows 005 and 010 marked closed with their closure records.

## Source verification

Verified 2026-12-16 against the tree at `9d945e8b4` (Milestone 005 + Milestone 010 implementation),
the focused test and guard runs listed in §4, and the clean live receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/005-slow-provider/`. The earlier
discarded attempt is named only as discarded evidence, not as a receipt.
