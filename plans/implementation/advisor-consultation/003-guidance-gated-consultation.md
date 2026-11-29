# Advisor Consultation Milestone 003 — Guidance-gated consultation

Status: ready for handoff

Repository baseline: `77f32ebed` on `feat/auto-20261126-cae46b00`. Re-read it at handoff:
this worktree carries a large uncommitted change set, so the line numbers below are evidence
for the shape of the code, not permanent addresses.

Source roadmap:

- `plans/subsystems/advisor-consultation-roadmap.md` §2 invariants, §7 M003, §8
  cross-cutting, §10 risks

Long-term requirements:

- `plans/000-long-term-specification.md` §4.2 explicit ownership
- `plans/000-long-term-specification.md` §4.6 progressive disclosure
- `plans/000-long-term-specification.md` §27 security requirements
- `plans/000-long-term-specification.md` §28 observability
- `plans/000-long-term-specification.md` §29 system invariants
- `plans/001-terminology-and-domain-model.md` §7 agent terms

Applicable ADRs:

- ADR-0070 (accepted 2026-11-29) — this milestone implements its five decision clauses and
  its amendment of the same date. It supersedes ADR-0067 clause 1 (required `focus`) and
  clause 6 (per-turn count), and restores clause 2 (input sized to the advisor's own window).
- ADR-0067 (accepted) — clauses 3, 4, 5, 7, 8, 9 and 10 remain in force and are not restated
  here.
- ADR-0054 (accepted) — the advisor's input stays the daemon-owned provider-visible sequence.
- ADR-0049 / ADR-0050 (accepted) — effort and capability selection are unchanged.

Primary class: capability, with an invariant core. The milestone **removes** a bound, so its
invariant is what remains: the turn's `ExecutionLimits`, the per-call deadline and
one-in-flight must be the only bounds, and no detector may reintroduce the removed one.

## 1. Objective

The `advisor` call becomes the call this line was ported from: no arguments, the whole
conversation as its input, a description that says *when* to consult, and no number limiting
how often a turn may consult. A failed consultation costs nothing because nothing is counted.

## 2. Why this milestone is ready

- **Hard dependency discharged.** ADR-0070 was accepted 2026-11-29, and M001 and M002 are
  conditionally closed. The live path was proved on 2026-11-28 — three consultations in one
  turn against `opencode_go/deepseek-v4.1-flash`, each returning substantive advice and each
  read back by the orchestrator — so this milestone edits a working call rather than creating
  one.
- **Every site is enumerated** in §3 together with the tests that construct it. Nothing here
  is left to be discovered mid-flight except the two reads W4 and W5 name.
- **The compatibility question is settled.** `Config`
  (`crates/codegg-config/src/schema.rs:404`) and `AdvisorConfig` (`:1964`) are
  `#[serde(default)]` and neither denies unknown fields — the file's only
  `deny_unknown_fields` is on `ReasoningCapabilityRecord` (`:152`) — so a file that still
  sets `max_consultations_per_turn` loads and the key is ignored.
- **No interface outside the advisor changes.** No protocol, storage, migration, scheduler or
  permission surface is touched; the tool stays read-only and unreachable from a delegated
  loop.
- **The one hidden bound is already known** (§3, "the ladder"). W4 exists because of it; the
  implementer does not have to discover it.

## 3. Current implementation evidence

### The count is threaded through five layers

1. **Configuration** — `AdvisorConfig::max_consultations_per_turn: Option<usize>`
   (`crates/codegg-config/src/schema.rs:1978`), resolved as `unwrap_or(4).clamp(1, 8)`
   (`:2002-2004`), merged at `:2017-2018`, pinned by clamp tests `:4799-4819`.
2. **Resolution** — `ResolvedAdvisor.max_consultations_per_turn` (`src/advisor.rs:107`), its
   hand-written `Clone` (`:121`), and its assignment inside `resolve` (`:251`).
3. **Turn state** — `AdvisorTurnState.consultations` (`:130`), the limit arm in
   `reserve()` (`:169-175`), and the test-only `consultations_used()` (`:186`).
4. **Refusal** — `AdvisorAdmissionError::PerTurnLimit(usize)` (`:141`) and the batch arm
   that turns it into a tool result (`src/agent/tool_batch.rs:1793-1802`).
5. **Operator surface** — the `/advisor` line `Maximum consultations per turn: {}`
   (`src/core/daemon_commands.rs:1026-1027`), asserted at `:1084` and `:1106`.

The same fact is also documented as an invariant and as operator truth in five places:
`architecture/config.md:234`, `architecture/agent.md:175`, `architecture/tui.md:1990`,
`docs/tui.md:182`, and `plans/subsystems/advisor-consultation-roadmap.md:55`.

### The argument is threaded through six

- `tool_definition()` requires it (`src/advisor.rs:723-740`; `required: ["focus"]` at
  `:737`).
- `validate_focus` (`:601-611`), with `MAX_FOCUS_CHARS` and
  `AdvisorError::InvalidFocus` (`:83`).
- `build_request` appends a synthetic `Requested review focus` user message (`:570-586`).
- `consult_accounted` threads it to the request (`:629-631`).
- `run_advisor_consultation`, the admitted-call tuple and the parse arm
  (`src/agent/tool_batch.rs:1633`, `:1637`, `:1761-1770`, `:1779`, `:1808-1810`).
- `ADVISOR_SYSTEM_PROMPT` tells the model that the requested focus is model-authored context
  (`src/advisor.rs:32`).

### The frontend consumes it, so this is not a daemon-only change

`extract_tool_target` has an advisor branch that reads `focus` and normalizes it as the
row's target (`crates/codegg-tui/src/components/messages.rs:473-486`). Its unit test feeds
`{"focus":"review parser"}` (`:4623-4673`).
`tests/tui_render/tui_main_buffer_collapsed_layout.inc` asserts the focus row (`:279-317`)
and the absent-focus row (`:319-335`). Both `architecture/tui.md:1990` and
`docs/tui.md:182` describe the focus as the row's target. Removing the argument therefore
retires a rendering path and two tests — a smaller surface, not a larger one.

### The ladder does not credit a third consultation, and that is the hidden cap

`ProgressObservation::action_key` is tool plus argument fingerprint
(`src/agent/progress_recovery.rs:293-299`), and a parameterless call has the same argument
fingerprint every time. `RecoveryController::observe` credits `novel_read` only for a key
the turn has never seen (`:385-391`), and `novel_read_result` only for a key seen
**exactly once** whose result changed (`:392-401`, the `same_action_count == 1` bound, whose
comment names its purpose: to stop volatile output resetting recovery forever). `detect` then
classifies any later occurrence of the same call as `ExactRepeat` (`:503-510`), and the loop
injects a control instruction for it — `src/agent/loop.rs:2229` builds the observation,
`:2270-2295` injects the text.

So with no argument to distinguish them, consultations **from the third on** read as a
repeated call. A long turn gets a `Recovery nudge: the observable exactrepeat pattern has not
produced progress` after every consultation past the second, and back-to-back consultations
climb to `Correct`, `RestoreBasePalette` and `Replan`. That is the per-turn limit returning
through the detector, which ADR-0070 clause 3 forbids in substance even though it removed the
field. It is work package W4, and it is why the ADR carries an amendment of the same date.

### The input bound is a fixed pair of constants, and the window is available but unused

`MAX_ADVISOR_MESSAGES = 20` and `MAX_ADVISOR_INPUT_CHARS = 20_000` (`src/advisor.rs:15-16`)
are applied by `project_messages` through character accounting (`:246-360`), and
`ResolvedAdvisor` carries no window. `ModelInfo.context_window: usize` exists
(`crates/codegg-providers/src/provider_core.rs:582`), and `0` appears in a provider test
helper, so a real catalog row may report `0` — a floor is therefore not optional.

### The static guard sees neither mechanism

`scripts/check_advisor_consultation.py` holds the authority boundary — no palette, no
permission registration, no scheduler submission, no subagent or plugin construction, no
writer permit, no approval-mode or sandbox effect — and asserts neither the `focus` parameter
nor the count. Nothing in today's suite would fail if the count were silently reintroduced;
W6 changes that.

**Known gaps this milestone closes.** A model must author a review question before it may ask
for a review. It cannot see how many consultations remain. A provider failure spends one. And
the number is a guess that a long turn may exhaust in its first minutes.

## 4. Invariants that must not regress

1. **No authority moves.** Read-only, no palette, no permission registration, no scheduler
   submission, no subagent or plugin construction, no writer permit, no approval-mode or
   sandbox effect. `check_advisor_consultation.py` stays green.
2. **One consultation in flight remains.** It is a concurrency guard, not a count: it keeps
   two provider calls from running at once in one turn and must never become a quota.
3. **The turn owns the bound.** `ExecutionLimits` (100 steps, 1,000,000 tokens, 600 s) and the
   per-call deadline (300 s default, clamped 30..=300) are untouched. No new number is
   introduced anywhere, including in a test fixture that would then teach the wrong shape.
4. **The projection's shape is unchanged.** System messages, the earliest user message, the
   original operator prompt and the newest messages are pinned or admitted exactly as they are
   today, with the same omission marker. Only the budget the shape is measured against may
   change (W5).
5. **No protocol, storage or migration change.**
6. **The tool stays unreachable from a delegated loop and from its own call.**
7. **Absent config stays invisible.** With no `[advisor].model` there is no `advisor` tool
   and `/advisor` reports off.
8. **Advice is model-visible text and nothing else.** No message content is logged, and the
   advice is appended as one tool result.

## 5. Scope

### In scope

- Removing the per-turn count and every surface that reports it.
- Making the call parameterless, and retiring the argument's consumers including the TUI row's
  target path.
- The tool description's call-site contract.
- Making changed advice count as progress, so the ladder stops acting as the count it forbade
  (W4).
- Sizing the projection from the advisor model's window, with today's constants as the floor
  (W5).
- The guard, the documentation, and the closure record.

### Explicitly out of scope

- `max_output_chars` passed as `max_tokens` — a units mismatch ADR-0070 records as a
  separate finding.
- Classifying a provider-side tool-call echo as `MalformedResponse` — also a separate
  finding, and the reason a degenerate reply is still returned as advice.
- Automatic consultation, multiple advisors, per-consultation cancellation, and a call
  palette.
- Session-scoped selection: M002 cancelled it on evidence, and this milestone does not reopen
  it.
- Any change to `ExecutionLimits`, the deadline, or the output cap.
- A new configuration knob for the projection. The window is the input; a knob would be a
  second one.
- Editing ADR-0067, M001's plan, M002's plan, or either closure record. Those are records of
  what was decided and shipped; ADR-0070 is how this line corrects them.

## 6. Required production changes

### Core/domain

`src/advisor.rs` emits a parameterless tool definition and an advisor request built from the
conversation alone. `ResolvedAdvisor` loses the count and, if W5's read allows it, gains the
advisor model's context window.

### Storage and migrations

None. Nothing about a consultation is persisted today and nothing is persisted by this
milestone.

### Protocol and DTOs

None. The row's loss of a target is a frontend consequence of the call's own shape, not a
field that has to be added or removed.

### Runtime and concurrency

`AdvisorTurnState` keeps `in_flight` and nothing else. `AdvisorReservation`'s `Drop` clears
it on every path including cancellation, which now matters more than before: it is the only
refusal left, so a leaked flag would wedge the tool for the rest of a turn. W4 adjusts one
progress-recovery rule; §3 names both candidate mechanisms and the property that binds them.

### Frontend or operator surface

The `/advisor` status loses its count line. `extract_tool_target`'s advisor branch stops
looking for a target, and the row renders the call's identity alone — which the existing
absent-focus test already proves is a readable row.

### Security and authorization

Unchanged. Removing an argument removes one parse of model-authored input; it adds no
authority and no new input.

### Documentation and static guards

`architecture/config.md`, `architecture/agent.md`, `architecture/tui.md`, `docs/tui.md`
and roadmap §2. `scripts/check_advisor_consultation.py` gains the assertions in W6. The
command-catalog guard is unaffected: no command is added or removed.

## 7. Ordered work packages

### W1 — Remove the per-turn count

Intent: the count exists in five layers and in five documents; it must exist in none.

Required changes: delete the configuration field, `resolved_max_consultations_per_turn` and
the merge arm; replace the clamp tests with a legacy-key load test; delete
`AdvisorTurnState.consultations`, the limit arm, `consultations_used()`,
`AdvisorAdmissionError::PerTurnLimit` and the batch refusal arm; delete the `/advisor` line
and the two assertions that pin it; correct `architecture/config.md`. Keep `in_flight` and
`AdvisorReservation`.

Acceptance evidence:

- A test reserves **nine** times in sequence and every reservation is `Ok`. Nine is above the
  old clamp maximum of eight, so no surviving count can pass it. Each reservation is dropped
  before the next is taken: holding one would fail on `in_flight`, which this test must not be
  measuring.
- A test proves a *failed* consultation does not refuse the next one — the behaviour the old
  counter got wrong.
- The in-flight refusal still fires when two advisor calls arrive in the same batch, and its
  message still names the in-flight reason.
- A configuration carrying `max_consultations_per_turn: 2` deserializes, and `/advisor`
  prints no count. `cargo test -p codegg-config` is green.

### W2 — Make the call parameterless

Intent: the conversation is the argument; a model should not have to author a question to ask
for a review.

Required changes: `tool_definition` becomes
`{"type":"object","properties":{},"additionalProperties":false}`; delete `validate_focus`,
`MAX_FOCUS_CHARS` and `AdvisorError::InvalidFocus` — a variant with no producer is a claim,
so it goes with its producer; `build_request` loses the parameter and the synthetic user
message; `consult_accounted`, `run_advisor_consultation`, the admitted-call tuple and the
parse arm lose it; `ADVISOR_SYSTEM_PROMPT` loses its sentence about a requested focus and
keeps the advice contract; `extract_tool_target`'s advisor branch returns no target.

Acceptance evidence:

- The published definition has no `required` entries and no properties, asserted from the
  definition the model receives rather than from a constant.
- A call with empty arguments is admitted and returns advice.
- A call that still carries a `focus` argument does **not** fail the turn: the argument is
  ignored and advice is returned. A model that guessed the old shape, or that replays a
  transcript, must not be punished for it. Assert the returned result, not the absence of an
  error string. ADR-0070's amendment of 2026-11-29 governs this case and supersedes the record's
  own compatibility sentence about an unknown-argument refusal: do not add a validator.
- The TUI renders an advisor call with no target and no panic; the two repurposed tests cover
  the present-and-absent cases as a single case.

### W3 — Put the call-site contract in the description

Intent: this is where "limit *when* it can be called" lives. It is model-visible guidance, not
runtime admission.

Required changes: the description carries, in this order, what the tool does and that the
whole conversation including tool results is forwarded; when to call; when not to; and how to
weigh what comes back. The required content is:

> Ask a configured second model for advice on your work so far. This tool takes no parameters:
> your entire conversation is forwarded automatically, including the task, every tool call and
> result, and what you have written in this turn. It returns advice; it does not read files or
> run commands for you.
>
> Call it BEFORE substantive work: before writing, before committing to an interpretation,
> before building on an assumption. If the task needs orientation first — finding files,
> reading code — do that, then call. Orientation is not substantive work; writing, editing and
> declaring an answer are. Also call it when you believe the task is complete, and before that
> call make your deliverable durable; when you are stuck, with errors recurring or an approach
> not converging; and when you are considering a change of approach. On a short reactive task
> where the next action is dictated by tool output you just read, you do not need to call it.
>
> Give the advice serious weight. If a step fails empirically, or primary-source evidence
> contradicts a specific claim, adapt. If your evidence points one way and the advice points
> another, do not silently switch: state the conflict in your reply and call once more.

Acceptance evidence: a test asserts the published description contains each of the five
conditions — before substantive work, when complete, when stuck, on a change of approach, and
the reactive-task exception — plus the conflict rule. It names no file, command or model.

### W4 — Make changed advice count as progress

Intent: §3's ladder finding. Without this package the milestone ships the count it deleted,
wearing a detector.

Required changes — **one** of these, chosen by the implementer and recorded:

- **(a)** the advisor observation's argument fingerprint becomes the fingerprint of the
  conversation actually forwarded, at `src/agent/loop.rs:2229`. This makes ADR-0070's own
  sentence — "the conversation is the advisor's real argument" — true in the code, and leaves
  the general recovery rule untouched.
- **(b)** `novel_read_result` additionally credits an *argument-free* read-effect call whose
  result changed (`src/agent/progress_recovery.rs:392-401`). An argument-free read cannot
  repeat itself by argument, so its changed result is the only evidence it can offer.

Neither may weaken the anti-volatility bound for argument-bearing read surfaces. If (a) needs
a side channel that does not exist, and (b) cannot be expressed without widening that bound,
this package is a stop condition (§14), not a licence to loosen the detector.

Acceptance evidence: five successive advisor observations with different results each return
`RecoveryDecision::Progress`; a byte-identical reply for the same key still returns
`Recover { EquivalentResult }`; an argument-bearing read whose result changes on every call is
still credited at most once; `cargo test -p codegg --lib progress_recovery` is green.

### W5 — Size the input from the model's window

Intent: restore ADR-0067 clause 2 as ADR-0070 clause 4 requires, without inventing a
conversion.

Required changes: first **read** whether the resolved provider exposes
`ModelInfo.context_window` at `resolve` time in `src/advisor.rs` without a new discovery
call, then either carry it on `ResolvedAdvisor` and make `project_messages`' character budget
`max(20_000, window / 2)`, or leave the field off and record that `0`/floor applies. A char
budget of half the window is safe by construction: a token covers at least one character, so
half the window in characters is at most half the window in tokens.

Acceptance evidence: with window `0` the projection is byte-identical to today's, asserted
against the current constants; with a non-zero window the admitted budget rises and the
message-count bound is unchanged; the pinned set and the omission marker are unchanged. No
chars-per-token ratio appears anywhere in the diff.

### W6 — Guard, documentation, closure

Intent: the shape cannot come back silently, and the record agrees with the product.

Required changes: `scripts/check_advisor_consultation.py` fails when the published
definition carries a required argument, when `src/advisor.rs` holds a per-turn counter, when
the configuration reintroduces `max_consultations_per_turn`, or when the description loses a
call-site condition; its `--self-test` injects each of those and proves the rejection. Then
`architecture/config.md`, `architecture/agent.md`, `architecture/tui.md`,
`docs/tui.md`, roadmap §2 and §10, and the closure record at
`plans/closure/advisor-consultation/003-status.md`.

Acceptance evidence: the guard fails on each injected violation and passes on the delivered
tree; `--self-test` is in the guard's own output; the docs name symbols that exist;
`python3 scripts/check_comment_budget.py` passes.

## 8. Failure, cancellation, restart, and contention semantics

- **Provider failure.** Returns an explicit tool result, logs a generic operator message plus
  the cause, and spends nothing — the next consultation is admitted. A test asserts the second
  call after a failure is admitted.
- **Cancellation.** A turn stop or a new operator message ends the consultation. The in-flight
  flag is cleared by `Drop` on that path too; because it is now the only refusal, a leaked
  flag would silently disable the tool for the rest of the turn, so the clear is asserted
  directly.
- **Deadline.** Unchanged: 300 s default, clamped 30..=300.
- **Restart.** No durable state exists to reconcile.
- **Contention.** Two advisor calls in one batch: the second is refused as in flight.
  Sequential calls: all admitted. A delegated loop has no advisor tool at all.
- **Duplicate delivery.** A replayed call returns fresh advice; nothing deduplicates it, and
  nothing should.

## 9. Compatibility and migration

- **Backward compatible.** An old `[advisor]` block that still sets the removed key loads and
  is ignored, proved by a test rather than by reading the schema.
- **Deliberate prompt change.** The advisor's request no longer carries a synthetic focus
  message. That is the milestone's point and is stated in the closure record.
- **No migration.** No storage, no schema version, no protocol negotiation.
- **Removal criteria.** Restoring a required argument and a count returns the product to
  M002's shape. Nothing durable depends on either.

## 10. Required tests

### Focused unit tests

- Nine sequential reservations succeed; the in-flight refusal still fires within one batch.
- A failure does not consume an admission.
- The definition has no required argument; a stray argument is ignored.
- The description carries all five conditions and the conflict rule.
- Five successive consultations with different advice are progress; identical advice is not.
- The projection at window `0` is byte-identical; at a non-zero window it is larger and still
  bounded.
- `format_advisor_status` prints no count, for off, resolved and unresolvable.

### Integration tests

- A turn that consults, acts, and consults again reaches the third and fourth consultation
  without a recovery instruction among its request messages. This is the regression test for
  §3's finding, and it must observe the request messages rather than the decision type alone.
- A batch of two advisor calls refuses the second and continues the rest of the batch.

### Restart and recovery tests

- Nothing durable: a restart with the same configuration advertises the same parameterless
  tool.

### Contention and cancellation tests

- Cancel mid-consultation, then consult again in the same turn: admitted, because the flag was
  cleared.
- The deadline path clears the flag as well.

### Security and negative tests

- `python3 scripts/check_advisor_consultation.py --self-test` rejects an injected required
  argument, an injected counter, and an injected configuration key.
- The tool is still absent from a child loop's registry.
- No message content reaches a log line on the new paths.

### Migration and compatibility tests

- A configuration carrying the removed key loads and resolves.
- Absent configuration keeps the tool unadvertised and `/advisor` reporting off.

## 11. Required verification commands

```bash
# narrow first
cargo test -p codegg --lib 'advisor::'
cargo test -p codegg --lib 'progress_recovery'
cargo test -p codegg --lib 'tool_batch'
cargo test -p codegg --lib 'daemon_commands'
cargo test -p codegg-config
cargo test -p codegg-tui --lib messages
cargo test -p codegg-tui --test tui_render

# static guards this surface must not break
python3 scripts/check_advisor_consultation.py --self-test
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_no_hardcoded_models.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
python3 scripts/check_comment_budget.py

# canonical sanity
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
```

Do not claim a command in the closure record that was not run. The unfiltered `tui_render`
family has eight pre-existing failures at this baseline, and one `command_catalog_m007d`
member is pre-existing red on a project identity; report the observed counts instead of
asserting the family green.

## 12. Documentation updates

- `architecture/config.md` — the advisor stanza loses the cap and gains one sentence that no
  per-turn count exists and that the turn's limits bound a run.
- `architecture/agent.md` — the interception paragraph says one in-flight consultation and no
  per-turn cap, and that changed advice is progress.
- `architecture/tui.md` — the row shows identity only; the forwarding disclosure and the
  turn-stop hint stay; the model is still absent because no event publishes it.
- `docs/tui.md` — the same two facts in operator terms.
- `plans/subsystems/advisor-consultation-roadmap.md` — §2's invariant bullet, §7's M003, §10's
  progress-recovery bullet, §11 and §12.
- `plans/registry.md` — the subsystem row and the dependency-ready row.
- No change to ADR-0067, M001's plan, M002's plan, or either closure record.

## 13. Acceptance criteria

1. No per-turn consultation count exists in configuration, resolution, turn state, refusal or
   the operator status, and nine sequential consultations in one turn are all admitted.
2. The published tool definition takes no arguments, and a call carrying a stray argument is
   still served.
3. The description carries the five call-site conditions and the conflict rule, and a test
   asserts each.
4. A third and a fourth consultation in one turn produce neither a recovery instruction nor a
   recovery decision, while identical advice for the same input is still a repeat.
5. One in-flight consultation remains the only consultation refusal, and it is cleared on the
   failure, cancellation and deadline paths.
6. The projection is sized from the advisor model's window where the catalog reports one, and
   is byte-identical to today where it reports `0`.
7. `scripts/check_advisor_consultation.py --self-test` proves it rejects an injected required
   argument, an injected counter and an injected configuration key.
8. No protocol, storage, migration, scheduling or permission surface changed, and the tool is
   still absent from a delegated loop.
9. The documentation names no count and no focus, and `verify.sh quick` exits 0 on the
   delivered tree.

## 14. Stop conditions

Stop and report rather than improvise when:

- **The window is not reachable** at `resolve` time without a new discovery call. Leave the
  floor, record the limitation in the closure record, and do not add the call.
- **W4 would require weakening the anti-volatility bound** on argument-bearing read surfaces,
  or a side channel that does not exist. Report which mechanism failed and what it needed; do
  not loosen the general rule, and do not add a tool-name exception to it.
- **A count reappears in any form** — a counter, a time window, a per-turn map, a rate
  limiter. That is the one thing this milestone exists to remove.
- **The row needs a protocol field** to stay readable. It does not: identity alone is the
  answer, and a new event or field is out of scope.
- **The guard cannot express an assertion** without scanning Rust with a regex. Use the
  existing scanner precedent (`scripts/rust_test_scan.py`) or assert on the published
  definition value; never regex-scan Rust.
- **A live-provider receipt is demanded.** It is not required here; §15 says why.
- **Repository evidence contradicts an invariant** in §4.

## 15. Closure evidence required

The closure record at `plans/closure/advisor-consultation/003-status.md` must contain:

- the delivered diff's shape, layer by layer, and which W4 mechanism was chosen with the
  reason;
- the exact commands run and their observed results, including the unfiltered `tui_render`
  counts and the `command_catalog_m007d` member;
- the nine-sequential-reservations test and the third-and-fourth-consultation integration test,
  quoted as observed results rather than described;
- the configuration load test proving the removed key is ignored;
- W5's answer — the window carried, or the floor kept and why;
- the guard's `--self-test` output;
- **no live-provider receipt**, stated plainly rather than glossed: the live path was proved on
  2026-11-28 with three consultations in one turn, and this milestone's evidence is the
  scripted matrix. Expensive inference is not spent to re-prove a path already proved.
- any deviation, with its reason, and whether it weakened an invariant (it may not).

## 16. Handoff notes

- **Serial writers.** `src/advisor.rs`, `src/agent/tool_batch.rs`,
  `src/agent/progress_recovery.rs`, `src/agent/loop.rs`,
  `crates/codegg-config/src/schema.rs` and `crates/codegg-tui/src/components/messages.rs` are
  touched by more than one package. W1 and W2 may land as one change — they are the same
  deletion and share `tool_batch.rs`'s tests — but W4 must not run concurrently with either.
- **W2's tests are the trap.** Several tests exist to *prove* the argument is required
  (`src/advisor.rs:978-992`, `src/agent/tool_batch.rs:4405-4407`). They must be replaced by
  the inverse assertion, not deleted, or the shape becomes unpinned in both directions.
- **Comment budget.** New comments count; bank rather than delete rationale.
- **Pre-existing reds, out of scope.** The eight `tui_render` failures and the stale
  `command_catalog_m007d` counts. Do not repair either here.
- **Build cost.** `CARGO_BUILD_JOBS=2 scripts/verify.sh quick` is slow; run the narrow tests
  first.
- **Environment.** Rust 1.89+, edition 2021. Never `--all-features` for a workspace sweep.
- **The ADR is the record.** W4's rationale lives in ADR-0070's amendment of 2026-11-29; do not
  re-argue it in a code comment beyond a line naming that amendment.
