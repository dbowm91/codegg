# Advisor Consultation M003 — Closure Status

Status: closed — implementation, the request-message integration assertion and the canonical
gates are green; the plan requires no live-provider receipt

Source implementation plan:

- `plans/implementation/advisor-consultation/003-guidance-gated-consultation.md`

Source subsystem roadmap:

- `plans/subsystems/advisor-consultation-roadmap.md`

Accepted design decisions:

- ADR-0070 (accepted 2026-11-29) — including its **amendment of the same date**, which
  corrects this record's own reasoning about the progress ladder and about an unexpected
  argument.
- ADR-0067 (accepted) — clauses 3, 4, 5, 7, 8, 9 and 10 remain in force; clauses 1 (required
  `focus`) and 6 (the per-turn count) are superseded, and clause 2 sizing is restored.

Repository baseline and branch: `77f32ebed` on `feat/auto-20261126-cae46b00`. M001 and M002
of this line were implemented in the same worktree.

## 1. Executive finding

The advisor call is now the zero-argument call the line was ported from. The conversation is
its input, its own description carries the conditions under which to consult, and **no
per-turn consultation count exists anywhere** — not in configuration, not in resolution, not in
turn state, not in a refusal, not in the operator status, and not in the progress detector.

What bounds a run instead is exactly what ADR-0070 says: the turn's `ExecutionLimits` (100
steps, 1,000,000 tokens, 600 s), the per-call deadline (300 s default, clamped 30..=300), and at
most one consultation in flight as a concurrency guard. A provider failure spends nothing,
because nothing is counted.

The request-message integration assertion the plan asks for is **obtained** (§6): four
consultations in one turn leave no recovery instruction in the request the primary model
receives. The live provider path was not re-proved — it was proved on 2026-11-28 with three
consultations in one turn, and expensive inference was deliberately not spent again.

## 2. The prerequisite defect found before any edit

The daemon writer stopped on the plan's §14 condition, and it was right to. `AdvisorTool`
declared `ToolCategory::ReadOnly` but inherited `ToolContract::legacy(...)`, whose
`effect_class` is `ToolEffectClass::default()` = `NonIdempotent`
(`src/tool/contract.rs:264-270`, `:588-593`). The loop derives a call's observed effect from
the **contract**, not the category (`src/agent/loop.rs:2229`), and `is_read_effect` accepts
only `ReadOnly | ReadValidate` (`src/agent/progress_recovery.rs:569`). So an advisor call was
never observable as read progress at all.

With `focus` present this was masked: every distinct focus produced a distinct argument
fingerprint, so each call looked like a fresh `novel_read`. **Removing the argument is what
exposes it** — with one fingerprint per turn, an incorrect effect class would have made the
third consultation read as a repeat regardless of its advice.

The fix is the truthful declaration, not a detector exception: `AdvisorTool` overrides
`contract()` and sets `effect_class: ToolEffectClass::ReadOnly`, leaving `caller_policy`
(`DirectOnly`), `idempotency` (`NonIdempotent`), `retry_policy.max_retries == 0` and
`cache_policy.enabled == false` at their conservative legacy defaults — a paid provider call
must not become automatically retryable by being declared a read. A test pins all four
alongside the effect class.

## 3. Delivered diff shape

- **Configuration** — `AdvisorConfig::max_consultations_per_turn`, its resolver, its merge arm
  and the three clamp tests are gone. A legacy block that still sets the key loads and is
  ignored, proved by a deserialization test rather than by reading the schema.
- **`src/advisor.rs`** — `ResolvedAdvisor` loses the count and gains `context_window`;
  `AdvisorTurnState` holds `in_flight` only, and `AdvisorReservation::drop` still clears it
  on every path; `AdvisorAdmissionError::PerTurnLimit`, `consultations_used()`,
  `validate_focus`, `MAX_FOCUS_CHARS` and `AdvisorError::InvalidFocus` are deleted, the last
  two because a variant with no producer is a claim; `build_request` and
  `consult_accounted` lose the parameter and the synthetic "Requested review focus" user
  message; `tool_definition` is parameterless; `contract()` declares the read effect; the
  projection budget is sized from the advisor model's own window.
- **`src/agent/tool_batch.rs`** — the focus parse arm is gone, the admitted tuple carries no
  focus, and the only admission refusal left is one-in-flight.
- **`src/agent/progress_recovery.rs`** — the argument-free read arm (see §4).
- **`src/agent/request_preparation.rs`** — passes the resolved budget into projection, keeping
  `project_messages` a pure function of its arguments.
- **`src/core/daemon_commands.rs`** — the `Maximum consultations per turn` line is gone; the
  deadline, the resolved model and the forwarding disclosure remain.
- **`crates/codegg-tui/src/components/messages.rs`** — `extract_tool_target` returns no
  target for `advisor` without parsing, so a parameterless call cannot fall into the generic
  key-extraction path.
- **`tests/tui_render/tui_main_buffer_collapsed_layout.inc`** — the row test is repurposed as
  `advisor_row_renders_identity_elapsed_stop_and_collapsed_advice` (identity adjacent to
  elapsed time, the `/stop` hint, advice hidden until expansion), and
  `advisor_row_omits_missing_or_empty_focus` is deleted because its subject no longer exists.
- **`scripts/check_advisor_consultation.py`** — four new assertions and six self-test
  injections (§5).
- **Documentation** — `architecture/config.md`, `architecture/agent.md`,
  `architecture/tui.md` and `docs/tui.md` no longer describe a count or a focus target, and
  `architecture/config.md` states the absence of a count positively.

## 4. The rule that replaced the removed cap

The count could not simply be deleted, because with one argument fingerprint per turn every
consultation from the third on would have been classified `ExactRepeat` and drawn a recovery
instruction — the removed cap returning through the detector. `novel_read_result` now has two
arms:

    let novel_read_result = is_read_effect(...)
        && successful
        && observation.error_class.is_none()
        && prior_result_changed
        && (same_action_count == 1
            || (argument_free && same_action_count >= 1 && !prior_result_identical));

The argument-bearing arm is unchanged: a read that changes its result is credited once, so a
model re-reading one file is still a loop. The argument-free arm credits a changed result only
when **no prior result for that call was identical** — so five different advices are progress,
while advice A, then B, then A again is a repeat and stays `EquivalentResult`.
`is_argument_free` compares the observation's fingerprint against `{}` and `Null` computed
through the existing `fingerprint`/`normalize_json` pair; no hash is hardcoded and no tool
name is special-cased.

## 5. Commands run and observed results

The focused Cargo commands below were run by the implementing writers; the parent observed the
guard, the self-test, the comment budget, the two test-quality guards, the catalog guard and the
canonical gate on the final tree. No number here is inferred.

- `CARGO_BUILD_JOBS=2 cargo test -p codegg-config` — **144 passed**, including the legacy
  `max_consultations_per_turn` load test.
- `CARGO_BUILD_JOBS=2 cargo test -p codegg --lib 'advisor::'` — **169 passed, 4 ignored**.
- `... 'tool_batch'` — **50 passed**; `'daemon_commands'` — **22 passed**;
  `'progress_recovery'` — **31 passed**; `'request_preparation'` — **23 passed**.
  These cover the nine sequential reservations (each dropped before the next), the ignored legacy
  argument, the same-batch in-flight refusal, admission after a provider failure, reservation
  release on cancellation and deadline, the parameterless progress rule, and the count-free
  status.
- `cargo fmt -p codegg -p codegg-config -- --check` and `cargo fmt -p codegg-tui -- --check`
  — clean.
- `cargo test -p codegg-tui --lib messages` — **96 passed, 0 failed**.
- `cargo test -p codegg-tui --test tui_render` — **1,249 passed, 8 failed**; none of the eight
  is advisor-related and all eight are the pre-existing baseline failures recorded in the plan.
- `python3 scripts/check_advisor_consultation.py` — **passed**. Its `--self-test` rejected
  every injection, including the four this milestone added: a required argument, a missing
  call-site condition, a per-turn counter, a reintroduced per-turn key, and a config document
  that stops stating the absence of a count.
- `python3 scripts/check_test_assertion_quality.py` — all checks pass.
  `python3 scripts/check_test_duplication.py` — all checks pass.
  `python3 scripts/check_command_catalog_ownership.py` — clean.
- `python3 scripts/check_comment_budget.py` — three files were over their recorded ceiling
  after the removals, so the corpus was banked rather than trimmed: 1,556 files, 141,116 comment
  lines, 1,261,075 words, ratio 0.1334. It then passes.
- `CARGO_BUILD_JOBS=2 cargo test -p codegg --test agent_loop -- advisor_consultation` —
  **1 passed**; the whole family — **573 passed, 0 failed, 1 ignored**. The family's first run
  failed one pre-existing member because `target/debug/codegg-sandbox-helper` was missing; the
  helper was built as `scripts/verify.sh` prescribes and the rerun was green, which is an
  environment step rather than a source change.
- `CARGO_BUILD_JOBS=2 scripts/verify.sh quick` — **exit 0**, "Quick verification passed",
  on the tree before §6's integration test landed. On the tree that carries it, the first run
  failed one guard rather than any test: `check_test_target_references` measures the root
  integration test *modules* and `architecture/overview.md` recorded 299 while the new
  `tests/agent_loop/advisor_consultation_m003.inc` makes 300. The row and its count
  reconciliation now read 300 and the guard passes, so the recorded figure is measured rather
  than adjusted to fit. The re-run on that same tree — the delivered tree — is **exit 0**,
  "Quick verification passed", with `check_test_target_references` reporting the true 300.

## 6. The request-message integration assertion (obtained)

The plan's §10 asks for an integration test in which a turn consults repeatedly and the
**request messages the primary model receives** carry no recovery instruction. That assertion is
**obtained** by `tests/agent_loop/advisor_consultation_m003.inc`: a scripted turn provider
issues four `advisor` calls with empty arguments, a second scripted provider serves four
distinct advices, and the request following the fourth result is asserted to contain all four
advice texts and **no message whose text begins `Recovery `** — across system, tool, user and
assistant content. It also asserts the advisor provider handled exactly four consultations, so a
passing run cannot be one where the consultations silently never happened.

The earlier stop on this item was wrong, and the reason is worth recording. `AgentLoop::new`
builds its own registry containing only the turn provider (`src/agent/loop.rs:407-408`), and
`tests/agent_loop/agent_loop_harness.inc` passes no registry, which is why the first attempt
concluded the harness could not host the scenario. `AgentLoop::set_provider_registry`
(`src/agent/loop.rs:1042`) is the seam: the test installs a registry holding the advisor
provider, and obtains the `advisor` stub through the public session factory
(`codegg::tool::factory::build_session_tool_registry`) because `codegg::advisor` is
crate-private — which is also what keeps the isolation guard's single-registration rule
satisfied instead of duplicating the registration site.

The four links that made the gap a narrow one, each still independently asserted:

1. the session tool factory registers the `AdvisorTool` stub, asserted by the isolation guard;
2. that stub's contract reports `ToolEffectClass::ReadOnly`, asserted by a new test;
3. the loop derives the observation's `effect_class` from exactly that contract through one
   expression (`src/agent/loop.rs:2229`), unchanged by this milestone;
4. a changed result on an argument-free read is `NewEvidence` and an identical one is
   `EquivalentResult`, asserted at the observation level.

The chain is now closed by the end-to-end observation above rather than left as an argument. No
part of this item is carried forward.

## 7. Deviations

1. **W4 mechanism (b), not (a).** Keying the observation on the conversation actually forwarded
   would need the projected messages at `src/agent/loop.rs:2229`, where they are not in scope;
   that is the "side channel that does not exist" the plan names as the condition for choosing
   (b). Recorded because it is a named choice, not a drift.
2. **The contract override, which the plan did not name.** §2 explains why it was necessary and
   why it is a truthful declaration rather than a widening. It is the smallest change that
   satisfies the plan's own prerequisite, and it leaves retry, cache, idempotency and caller
   policy untouched.
3. **The guard's documentation check asserts a positive claim** ("no per-turn consultation
   count" must appear in `architecture/config.md`) instead of forbidding the key's name. The
   first version forbade the name, which made a compatibility sentence that must name the key
   fail the guard — a guard defect, corrected, with a self-test injection added for the new
   assertion. A test that proves a legacy key is ignored must also be free to spell it.

## 8. What this milestone did not change

- No protocol, storage, migration or `STORAGE_LAYOUT_VERSION` change.
- `ExecutionLimits`, the per-call deadline, the output cap, and the one-in-flight guard.
- The advisor's authority: still read-only, no palette, no permission or human wait, no scheduler
  submission, no subagent or plugin, no writer permit, no configuration mutation.
- `max_output_chars` passed as `max_tokens`, and classifying a provider tool-call echo as a
  malformed response, remain separate findings under ADR-0070 and were not touched.

## 9. Status semantics

**Closed.** The implementation is complete for W1–W5 plus the guard and the documentation, the
integration assertion in §6 is obtained, and the canonical gate exits 0 on the delivered tree.
Unlike M001 and M002, this milestone carries no outstanding evidence item: its plan required no
live-provider receipt, and the live path had already been proved once on 2026-11-28.

## 10. Follow-on

- The `tests/agent_loop` member named in §6 has landed
  (`tests/agent_loop/advisor_consultation_m003.inc`), so the acceptance list is complete and no
  item is carried forward.
- Observe consultations per long turn on a real run before any further tuning: the spend profile
  ADR-0070 accepted is bounded by the turn, and the call-site contract is guidance rather than
  admission.
- The other open items on neighbouring lines are **not** M003's: ADR-0069 rule 6 (executed
  evidence) and roster M005's typed-default refusal belong to the agent-roster line.
