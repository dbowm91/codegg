# Harness Usability and Provider Resilience Milestone 019 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/019-lax-provider-inactivity-defaults-and-stream-activity.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Accepted ADR: `plans/adrs/ADR-0099-lax-provider-inactivity-defaults-and-stream-activity.md`.

Repository baseline reviewed: `65c9cddef`.
Implementation commit: `0cd933953` — fix(provider): raise inactivity defaults and emit stream activity (M019);
architecture citation sync `2d3f0a683`.
Live acceptance at clean `2d3f0a683`: WP C iteration 3 receipt
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-3/`.

## 1. Executive finding

Milestone 019 is closed. Default provider setup, first-event and inter-event inactivity bounds
are now 1,800,000 ms (30 minutes), and `ChatEvent::StreamActivity` provides content-free
liveness from `wire::shared_stream` for buffered tool-call argument deltas and filtered private
reasoning. `stream_once_inner` restarts the active inactivity wait on activity without marking
visible output, incrementing `decoded_event_count`, persisting or replaying. No total deadline,
pre-output-only retry, retry default 3/ceiling 8 and prompt cancellation are unchanged.

The clean WP C iteration 3 at `2d3f0a683` completed the exact prompt: wall 1,778,235 ms,
`ttfs_ms=53000`, 174 ledger rows all `deepseek/deepseek-v4.1-flash` at `max`,
`unrecovered_failed_rows=0`, `final_ledger_outcome=ok`, `timeout_log_lines=0`,
`stop_log_lines=0`, `key_leak_audit=LEAK_FILES=none`, and `agentfindings.md` present at
34,222 bytes (sha256 `79edff3d973af79980dd11e63ffabedfcc8da4e7ae911560118806ac527e4956`).

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Setup, first-event and idle defaults are 1,800,000 ms | `crates/codegg-config/src/schema.rs` constants; schema tests resolve `Duration::from_secs(1800)` for all three phases; partial config keeps the new defaults | pass | Documented in `architecture/config.md`, `docs/configuration.md`, `docs/providers.md`, `codegg.example.jsonc` |
| `ChatEvent::StreamActivity` is content-free liveness | `crates/codegg-providers/src/provider_core.rs` variant and doc comment; exhaustive matches ignore it in `opencode_go.rs`, `loop_output.rs`, `processor.rs`, `transcript.rs` | pass | Never persisted and never marks visible output |
| Stream activity restarts the active bound without visible output | `stream_once_inner` handles `StreamActivity` before `decoded_event_count` and before visible output; tests `stream_activity_resets_the_first_event_bound_without_visible_output` and `stream_activity_resets_the_inter_event_bound` | pass | No replay after activity; activity is not pushed to `events` |
| Buffered tool-call argument deltas emit activity | `wire::shared_stream`; test `buffered_tool_call_argument_deltas_emit_stream_activity_before_the_tool_call` asserts activity before the completed `ToolCall` | pass | Suffix of `OPENCODE_GO_CHAT_NARRATE_THEN_ACT` split in half |
| Filtered private reasoning emits activity without content | Test `filtered_private_reasoning_emits_stream_activity_without_reasoning_delta` (policy `include_reasoning_content: false`) | pass | No `ReasoningDelta` emitted |
| Default-bound long waits still accepted | Tests `delayed_first_event_is_allowed_within_stream_idle_bound` and `default_first_event_bound_accepts_a_1500_second_wait` | pass | 1,500 s wait succeeds under the 1,800 s bound |
| No total deadline; retry only before visible output; default 3/ceiling 8 | ADR-0099, `architecture/provider.md`, `architecture/retry.md`; existing retry and visible-output tests unchanged | pass | Contract preserved |
| Live WP C iteration 3 completes without timeouts | `verdict.txt`: `admission_status=completed`, `wall_ms=1778235`, `ttfs_ms=53000`, 174 ledger rows, `unrecovered_failed_rows=0`, `final_ledger_outcome=ok`, `timeout_log_lines=0`, `stop_log_lines=0`, `agentfindings_present=true` | pass | Model and effort exact; `effective_policy_display=max yolo · workspace-write` |
| Key safety and clean provenance | `key_leak_audit=LEAK_FILES=none`; `git_status_sha256` clean-tree digest; binary sha256 recorded | pass | No leaked keys in receipts |
| Documentation, ADR and guards | ADR-0099 accepted; `architecture/provider.md`, `config.md`, `retry.md`, `agent.md` and the user docs updated with dated verification; comment budget 497 lines; test portfolio banked to 19,562; `scripts/verify.sh quick` passed | pass | `codegg validate --config codegg.example.jsonc` passed |

## 3. Production implementation evidence

- `crates/codegg-config/src/schema.rs`: `DEFAULT_PROVIDER_SETUP_TIMEOUT_MS`,
  `DEFAULT_PROVIDER_FIRST_EVENT_TIMEOUT_MS`, `DEFAULT_PROVIDER_IDLE_TIMEOUT_MS` = 1,800,000.
- `crates/codegg-providers/src/provider_core.rs`: `ChatEvent::StreamActivity`.
- `crates/codegg-providers/src/wire.rs`: `shared_stream` emits `StreamActivity` for a
  filtered event and for non-empty bytes that produce no `ChatEvent`.
- `src/agent/provider_turn.rs`: `stream_once_inner` intercepts `StreamActivity` before
  `decoded_event_count`, traces `provider_stream_activity`, and continues; `chat_event_kind`
  returns `"stream_activity"`.
- Exhaustive-match ignore arms: `crates/codegg-providers/src/opencode_go.rs`,
  `src/agent/loop_output.rs`, `src/agent/processor.rs`, `src/agent/transcript.rs`.
- Tests: schema default tests; `delayed_first_event_is_allowed_within_stream_idle_bound`,
  `default_first_event_bound_accepts_a_1500_second_wait`,
  `stream_activity_resets_the_first_event_bound_without_visible_output`,
  `stream_activity_resets_the_inter_event_bound`;
  `buffered_tool_call_argument_deltas_emit_stream_activity_before_the_tool_call`,
  `filtered_private_reasoning_emits_stream_activity_without_reasoning_delta`.

## 4. Verification executed

```bash
cargo test -p codegg-config --lib -- provider_timeout
cargo test -p codegg-providers --lib -- wire
cargo test -p codegg --lib -- provider_turn
cargo fmt
scripts/verify.sh quick
```

- Schema, wire and provider-turn focused tests passed, including the four new activity tests.
- Comment budget passed at 497 lines for `provider_core.rs`; test portfolio banked 19,558 → 19,562
  for the four M019 tests; test duplication, assertion quality, doc budget, first-party skills and
  planning guards passed; `scripts/verify.sh quick` passed on the implementation and doc commits.
- `codegg validate --config codegg.example.jsonc` passed.
- Live: WP C iteration 3 verdict above; `turn_request_ledger` 174 rows, 173 `ok` and one
  `streaming`; `turn_admission_rows=1` with `completed`; runtime preference after
  `yolo||{"mode":"effort","level":"max"}`.

## 5. Invariant review

- No total provider inference deadline was added.
- Retry occurs only before visible output; no replay after visible output or activity.
- Cancellation aborts setup, first-event, idle and retry waits promptly (observed for the
  cancelled research child and delegated worker).
- Activity carries no content, is never persisted, never marks visible output and never increments
  `decoded_event_count`.
- Explicit configs still override the defaults.

## 6. Failure and recovery review

A silent stream still times out at the active phase bound; activity restarts that bound. Pre-output
timeout retries within `retry_attempts`; a post-visible timeout remains a superseded failure with
no replay. Cancellation is unchanged; restart/continue consume the same terminal outcome.

The iteration-3 cancellation of the research child and its delegated worker left one
`turn_request_ledger` row with `outcome=streaming` (session
`2877462c-0af0-489e-adbc-4431cceda347-sub-3`, `turn_index=9`, `created_at_ms=1797507892847`)
and no `turn_admission_receipt` row for child sessions. Cancellation aborted promptly and
`unrecovered_failed_rows=0` / `final_ledger_outcome=ok` still hold.

## 7. Migration and compatibility review

No storage migration. Configs without `timeout` pick up the new defaults; explicit bounds are
unchanged. `ChatEvent` gains a variant and exhaustive consumers ignore it.

## 8. Security review

Activity is content-free and carries no bytes, reasoning text or persistence. No authority,
network or credential path changed. Receipt key-leak audit `LEAK_FILES=none`.

## 9. Documentation and operations

- `architecture/provider.md`: stream liveness paragraph, configuration table, dated verification.
- `architecture/config.md`, `architecture/retry.md`, `architecture/agent.md`: defaults and
  liveness citations with dated source verification.
- `docs/providers.md`, `docs/configuration.md`, `codegg.example.jsonc`: 1,800,000 ms
  defaults and activity bullet.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| A cancelled delegated child's in-flight provider turn leaves a `streaming` ledger row (`...-sub-3` turn 9) with no admission receipt | low | Cancellation aborted promptly; `unrecovered_failed_rows=0` and `final_ledger_outcome=ok` hold; recorded for a later ledger-cleanup decision |
| Iteration-3 `agentfindings.md` reports research child progress invisibility/stall diagnosis, research retrieval filtering and missing answer, `list`/`glob`/`repo_map` discovery noise, browser availability gating, websearch failover hints, preflight warnings, `tool_program` compile-error classification, task lifecycle diagnostics, subagent `tool_program` parity and P2 polish | medium/low | New findings from the successful iteration; tracked as successor corrective plans M020+; Plan 009 remains active for WP C iterations 4–5 |

## 11. Roadmap disposition

Milestone 019 is closed and the roadmap row is marked closed. Plan 009 remains active because
iteration 3 surfaced new findings that require successor corrective plans and another live
iteration.

## 12. Registry updates

- `plans/registry.md`: milestone row 019 marked closed with this closure record; subsystem row
  and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 019 marked closed;
  dated verification entry appended.

## Source verification

Verified 2026-12-17 against `0cd933953` (implementation), `2d3f0a683` (doc citations), and the
iteration-3 receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-3/`
(`verdict.txt`, `provenance.txt`, `daemon-log.txt`, `db/turn-request-ledger.txt`,
read-only database queries).
