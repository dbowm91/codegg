# ADR-0070: Advisor Consultation Is Guidance-Gated, Not Budget-Capped

Status: accepted

Date: 2026-11-29

Decision owners: project maintainers

Related specification sections:

- `plans/000-long-term-specification.md#42-explicit-ownership`
- `plans/000-long-term-specification.md#27-security-requirements`
- `plans/000-long-term-specification.md#28-observability`
- `plans/000-long-term-specification.md#29-system-invariants`
- `plans/001-terminology-and-domain-model.md#7-agent-terms`
- `plans/001-terminology-and-domain-model.md#10-provider-terms`
- `plans/002-long-term-roadmap.md#phase-2--eggpool-and-daemon-owned-provider-connections`

Affected subsystem roadmaps:

- `plans/subsystems/advisor-consultation-roadmap.md` (adds M003)

Related ADRs:

- ADR-0067 (accepted) — this record **supersedes its clause 1 (required `focus`) and
  clause 6 (per-turn count)**, and restores its clause 2 sizing rule (the advisor model's
  own context window). Every other clause remains in force and is not restated here.
- ADR-0054 (accepted) — the advisor's input stays the daemon-owned provider-visible sequence.
- ADR-0049 / ADR-0050 (accepted) — effort and capability selection are unchanged.
- ADR-0052 (accepted) — `/advisor` command ownership is unchanged; only its status text changes.

## Context

ADR-0067 settled Option A: a bounded second-model read, exposed as an `advisor` tool with
one **required** `focus` argument, at most 4 consultations per turn (clamped 1..=8), one in
flight. Two things have changed since acceptance.

1. **A live run spent a quarter of the budget on an artifact.** On 2026-11-29 the
   consultation ran end to end against `opencode_go/deepseek-v4.1-flash`. One turn used three
   of its four consultations, and one of those returned a provider-side `<tool_call>` echo
   rather than advice. The counter charged the failure; the rest of the turn had one
   consultation left. A budget that a provider artifact can consume is a tax on flakiness,
   not a spend control.
2. **The ladder rationale for `focus` no longer holds.** Clause 1 required the argument
   because an argument-less tool called twice presents one `action_key()` and reads as a
   loop. `ProgressSignal::NewEvidence` is now also credited from `novel_read_result`: a
   read-only call whose *result* differs from its previous occurrence is evidence
   (`src/agent/progress_recovery.rs`). Two consultations differ in their advice, so the
   second is progress by construction; only a byte-identical reply twice is a repeat. The
   conversation is the advisor's real argument.

The reference implementation this line was ported from takes **no parameters**, forwards the
whole conversation, and carries **no numeric cap**. Its limit is a call-site contract in the
tool's own description: consult before substantive work, when stuck, when considering a
change of approach, and before declaring the task complete; skip it when the next action is
dictated by tool output just read.

## Decision drivers

- Straightforward for the model to call. A required argument it must author, plus a quota it
  cannot see, is the reported weakness of the current shape.
- Bounded spend that does not charge provider failures.
- No second authority.
- Simplicity: one mechanism, not a second admission machine.
- Frontend neutrality.

## Considered options

### Option A — Keep the count, raise the ceiling (8 to e.g. 32)

- Benefits: smallest diff; existing semantics preserved.
- Costs: still invisible to the model; still charges failures; still a guess; still requires
  a config migration to make the number usable.

### Option B — Rate-based budget (N per interval of turn wall clock)

- Benefits: cost control that tracks turn length, which is what the operator actually cares
  about.
- Costs: new clock state and a second accounting path inside the loop, for a quantity the
  turn's own time limit already bounds.

### Option C — Guidance-gated, no count (selected)

- Benefits: the tool becomes a zero-argument call; a provider failure costs nothing; the
  counter, its state and two refusal paths are deleted; the bound that remains is the turn's
  own.
- Costs: within one turn the model may consult as often as it judges necessary. Bounded by
  the turn's step, token and time limits, the per-call deadline, and one-in-flight.

## Decision

**Option C.** The advisor is a guidance-gated second-model read with no per-turn count.

1. **Surface** (supersedes clause 1). A tool named `advisor` with **no arguments**. The
   conversation is its input, not its parameter. It is advertised only when `[advisor].model`
   resolves, never to a delegated/child loop, and never to the advisor's own call.
2. **Call-site contract** (new). The tool description carries the reference implementation's
   conditions: consult before substantive work (before writing, before committing to an
   interpretation, before building on an assumption), after any orientation the task needs;
   when stuck (errors recurring, approach not converging); when considering a change of
   approach; and when the model believes the task is complete, before it says so. Not when
   the next action is dictated by tool output just read. Advice is weighed: where it
   conflicts with primary evidence the model states the conflict and consults once more.
   This is model-visible guidance, not runtime admission.
3. **Bounds** (supersedes clause 6). No per-turn count, and no
   `[advisor].max_consultations_per_turn`; the field is removed, and an existing file that
   sets it still loads (`Config` and `AdvisorConfig` are `serde(default)` without
   `deny_unknown_fields`). What bounds a run instead: the turn's `ExecutionLimits`
   (defaults 100 steps, 1M tokens, 600 s), the per-call deadline (300 s default, clamped
   30..=300), and **at most one consultation in flight** — a concurrency guard, not a count.
4. **Input sizing** (restores clause 2). The projection is sized from the advisor model's own
   context window (`ModelInfo.context_window`). Where the catalog reports no window — `0` for
   `opencode_go` today — the current fixed floor applies. The pinning shape and the omission
   marker are unchanged: system messages, the earliest user message, the original operator
   prompt, the newest messages.
5. **Unchanged from ADR-0067**: authority (3), output cap (4), selection (5), failure (7),
   accounting (8), cancellation (9), advice contract (10).

## Consequences

**Positive.** The call is a zero-argument tool, which is the form a model uses most reliably.
A provider failure no longer spends the turn's allowance. There is no number to tune and no
config migration to write. Less code: a counter, its shared state and two refusals go.

**Negative.** Cost is bounded by the turn rather than by a consultation count, so a model
that over-consults spends the turn's budget on consultations. The mitigations are the
call-site contract, the deadline and one-in-flight; consultations per turn should be observed
on a long run before any further tuning. A degenerate reply is still returned as advice:
classifying a tool-call echo as a malformed response is a separate finding and is not decided
here.

**Neutral.** Identical advice twice remains a repeat, because the ladder credits a *changed*
result, not a repeated call.

## Compatibility and migration

- Configuration: the key is removed. A file that sets `max_consultations_per_turn` loads and
  ignores it, because neither `Config` nor `AdvisorConfig` denies unknown fields. Absent
  `[advisor].model` still means off.
- Tool schema: `focus` disappears. A model that sends an unexpected argument receives the
  ordinary unknown-argument refusal.
- Surface: `/advisor` loses its "Maximum consultations per turn" line; everything else it
  reports is unchanged.
- No protocol change, no storage change, no migration, no `STORAGE_LAYOUT_VERSION` bump.

## Security and reliability implications

- **Authority is unchanged.** A consultation still cannot act: no palette, permission or
  human wait, no approval or sandbox mutation, no scheduler submission, no subagent or
  plugin, no writer permit, no config mutation, no network tool. Only the returned text
  enters the conversation.
- **Forwarding disclosure stays on the operator surface**, because the whole conversation is
  still sent to the advisor provider.
- **Spend.** The new risk is per-turn spend, bounded by the turn's own limits and the per-call
  deadline. Removing the counter removes a fail-closed refusal: before this record, a turn
  that had spent its allowance lost the tool with no way back.
- **No new durable state.** The one-in-flight guard is in-memory and per turn.

## Verification

- Two consultations in one turn both execute; no per-turn refusal exists anywhere in the tree.
- A configuration that carries `max_consultations_per_turn` still loads.
- The advertised schema has no properties and no `required` list.
- A changed read result still yields `NewEvidence`, so a parameterless advisor is not a loop.
- `python3 scripts/check_advisor_consultation.py --self-test` rejects an injected `focus`
  parameter or an injected per-turn counter.
- `scripts/verify.sh quick` exits 0.

## Supersession

Supersedes ADR-0067 clauses 1 and 6, and restores the context-window sizing of its clause 2.
ADR-0067 remains accepted and immutable as a record; where the two disagree, this record
governs. No clause of ADR-0067 other than 1, 2 (sizing) and 6 is affected.

## Amendment of 2026-11-29 — the ladder's second-consultation rationale does not extend itself

The Consequences section above says identical advice twice remains a repeat "because the ladder
credits a *changed* result, not a repeated call", and Verification says a changed read result
still yields `NewEvidence`. Both are true only for the **second** consultation of a turn, and
this record as accepted overstates them.

`RecoveryController::observe` credits `novel_read` only for an action key the turn has never
seen, and `novel_read_result` only for a key seen **exactly once** — the
`same_action_count == 1` bound (`src/agent/progress_recovery.rs:392-401`). `detect` then
classifies every later occurrence of the same call as `ExactRepeat` (`:503-510`), and the loop
injects a recovery instruction for it (`src/agent/loop.rs:2229`, `:2270-2295`). A parameterless
call has one argument fingerprint, so consultations **from the third on** read as a repeated
call: a nudge after each, and back-to-back consultations climbing to `Correct`,
`RestoreBasePalette` and `Replan`.

That is the per-turn cap returning through the progress detector, which clause 3 forbids in
substance. Two corrections therefore bind this record's implementation (M003 W4):

- A consultation whose advice changed is progress, and identical advice for the same input is
  still a repeat. Either the advisor observation is keyed on the conversation actually
  forwarded — its real argument — or an argument-free read-effect call whose result changed is
  credited. Neither may weaken the anti-volatility bound for argument-bearing read surfaces.
- An unexpected argument on the call is **ignored and the consultation is served**, not refused
  as unknown. The compatibility paragraph above says "unknown-argument refusal"; the
  implementation must not add a validator this milestone would otherwise not need, and a model
  replaying a stale transcript should still receive advice. The description states that the
  tool takes no parameters.

Everything else in this record stands.
