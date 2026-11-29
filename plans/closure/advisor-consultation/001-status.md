# Advisor Consultation M001 — Closure Status

Status: closed 2026-11-29 — implementation complete, `verify.sh quick` green, and the live-provider receipt obtained (`receipts/20261129-live-receipt.md`)

Source implementation plan: 

- plans/implementation/advisor-consultation/001-bounded-second-model-consultation.md

Source subsystem roadmap:

- plans/subsystems/advisor-consultation-roadmap.md

Accepted design decision:

- plans/adrs/ADR-0067-advisor-consultation-is-a-bounded-second-model-read.md

Repository baseline and branch: 77f32ebed072dcbd58ae9981c7983eb50494a538 on feat/auto-20261126-cae46b00

## 1. Executive finding

M001's implementation is present in the worktree. A configured turn can consult a separately resolved provider through the advisor tool; the loop prepares a bounded projection of the provider-visible conversation, the tool batch intercepts the call before ordinary registry dispatch, and the consultation has no tool palette or independent authority. Deadline, per-turn admission, one-in-flight, cancellation, fail-open tool results, and turn usage attribution are implemented and covered by scripted-provider tests.

This record does **not** mark M001 fully closed. Three pieces of closure evidence remain outstanding:

1. No provider-backed live receipt was obtained. Validation used the scripted provider and no live invocation was made, so there is no real-provider success/unavailable/cancellation or rendered-row receipt to cite.
2. CARGO_BUILD_JOBS=2 scripts/verify.sh quick stops at cargo fmt --check --all because crates/codegg-config/src/schema.rs remains unformatted. That file was left untouched during the scoped formatting pass; the canonical gate therefore did not pass.
3. The implementation plan requests a verbatim owner answer about focus. The readable session records did not yield that original reply. ADR-0067 formally records the accepted decision, but this closure does not misrepresent ADR prose as a verbatim chat response.

No protocol, DTO, migration, storage-layout-version, built-in agent, or AgentRuntimeKind change was made for M001. No live receipt is claimed.

## 2. Delivered diff shape and ownership seam

The consultation service and typed session-only refusing stub are in src/advisor.rs. The loop builds the already-bounded advisor context in src/agent/loop.rs; tool definitions are gated and excluded from child loops in src/agent/request_preparation.rs; and src/agent/tool_batch.rs::execute_tool_calls_impl intercepts advisor before registry dispatch. That batch path owns consultation admission and usage accounting. src/tool/factory.rs and src/lib.rs wire the session-only stub/module.

Other M001 implementation/config/verification files changed:

- crates/codegg-config/src/schema.rs, paths.rs, provenance.rs, config_catalog.rs — additive advisor config and catalogue support.
- scripts/check_advisor_consultation.py — isolation guard with a mutation self-test; wired through scripts/verify.sh and .github/workflows/ci.yml.
- architecture/agent.md and architecture/config-catalog.md — call and configuration ownership.
- docs/comment-budget.toml — comment-budget bank for the added rationale.
- Turn seam changes in src/agent/follow_up.rs and the files above.

The worktree was already dirty and contains unrelated agent-roster/configuration work. This session did not clean or normalize it, and did not commit, stash, switch branches, or edit the roadmap. Under the assigned plan-file restriction, this closure record is the only plans/ path written by this session.

## 3. Requirement-to-evidence matrix

| Requirement | Evidence | Result |
|---|---|---|
| Additive config, clamps, distinct [advisor]/[tool_advisor] handling, unresolved-model refusal | crates/codegg-config/src/schema.rs test advisor_config_is_additive_clamped_and_distinct_from_tool_advisor; src/advisor.rs resolution tests | pass in focused tests |
| Bounded projection and omission marker; original operator prompt pinned | projection_keeps_system_earliest_and_newest_and_names_omissions and projection_pins_original_user_prompt_even_when_old | pass in advisor test filter |
| Advisor request uses its own model/effort and has no tools | advisor_request_has_no_tools_and_uses_advisor_selections | pass in advisor test filter |
| Required bounded focus and refusing direct stub | tool_definition_requires_bounded_focus_and_direct_execution_refuses and direct_stub_execution_refuses_instead_of_returning_empty_advice | pass in advisor test filter |
| Interception before registry dispatch; successful usage charged to turn | intercepted_advisor_call_uses_provider_and_never_dispatches_registry_tool asserts the registry spy stays at zero and the reported 13 input / 7 output tokens update the loop totals | pass in tool-batch tests |
| Duplicate in-flight and per-turn cap | duplicate_calls_in_one_batch_refuse_the_second_as_in_flight; per_turn_cap_refuses_before_provider_request | pass in tool-batch tests |
| Child loop does not advertise/register advisor | advisor_definition_requires_resolution_and_is_absent_in_child_registry | pass in tool-batch tests |
| Absent config preserves provider-visible request | absent_advisor_config_preserves_complete_provider_request_snapshot compares full request snapshots for baseline and dormant-config runs | pass; details in §5 |
| Isolation guard and negative mutation tests | scripts/check_advisor_consultation.py; exact output in §7 | pass |
| Existing frontend tool-row path | M001 emits ordinary tool start/completion results; the serial TUI render family was run, with 1,248 passing and the eight documented baseline failures | existing generic row path exercised; no live advisor-row receipt |
| No protocol/storage/migration change | implementation diff and scoped file inventory | pass; no such surface changed |

## 4. Scripted-provider matrix

The scripted provider and focused tests exercise the following outcomes. These are local deterministic tests, not claims about a live provider.

| Case | Observed outcome |
|---|---|
| Successful consultation | One review result tool result; provider receives no tools; registry spy is not called; 13 input and 7 output usage tokens are attributed to loop totals. |
| Provider request error | Returns an explicit advisor-provider-failed tool result; the tool batch completes with a tool error rather than failing the turn driver. |
| Empty stream | Returns the explicit empty-response error/result. |
| Malformed/non-text response | Returns the explicit no-usable-text-advice error/result. |
| Output beyond configured cap | Returns bounded text with the cutoff note; integration test asserts the result is at most 6,000 characters. |
| Unknown explicit provider/model and unknown bare model | Distinct typed refusal messages; provider stream-call counter remains zero. |
| Over-window projection | Keeps system messages, earliest operator message, newest messages and a marker naming omitted source indexes. |
| Old original prompt | Original prompt remains pinned when the ordinary window would otherwise drop it. |
| Under-window projection | Preserves the provider-visible sequence exactly. |
| Tool-result instruction | Projection retains the text as evidence while the fixed system prompt marks tool/file/web instructions as untrusted data, not requirements. The test establishes the input hierarchy, not model obedience. |
| Concurrent duplicate calls | Second call in the same batch is refused as already in flight; only one provider request occurs. |
| Per-turn cap | After four reservations at the default limit, the next consultation is refused naming cap 4 without a provider request. |
| Deadline | A pending provider future is cancelled/dropped; result is DeadlineExceeded. |
| Turn cancellation | Pending provider future is dropped; result is TurnCancelled. |
| New operator message | Consultation ends with NewOperatorMessage, and the new message remains in the loop's pending-steer state. |
| Definition/recursion | Resolved session advertises required bounded focus; child definitions omit advisor; advisor request has tools: None. |
| Direct registry-stub execution | Refuses with a typed error pointing to the agent-loop interceptor; it cannot silently claim a consultation occurred. |

The end-to-end live-provider cases described in the plan's §16 handoff note were not run. The scripted matrix above does not substitute for that receipt.

## 5. Compatibility and ledger findings

The absent-config test is src/agent/tool_batch.rs::absent_advisor_config_preserves_complete_provider_request_snapshot. The provider spy captures format!("{request:?}").into_bytes() for the baseline and dormant-advisor runs, then asserts assert_eq!(dormant[0], baseline[0]). Both runs make one provider request. ChatRequest has no common wire serializer because adapters own encoding; thus this is equality of every provider-visible request field via its complete debug snapshot, not a byte comparison of adapter-specific wire encodings.

Ledger finding: src/agent/provider_turn.rs::ledger_open_attempt constructs the turn-owned TurnRequestAttempt and records it through TurnRequestLedgerStore::record_attempt. Advisor calls are intercepted in src/agent/tool_batch.rs and do not pass through that turn-owned ledger seam. No advisor ledger row is written. Advisor-reported usage instead feeds the existing loop counters / goal-accounting path. No schema or storage change was introduced.

## 6. Focus decision and quotation blocker

The formal accepted decision is unambiguous: focus remains a required, bounded string argument; no nonce, counter, timestamp, or extra argument is added. ADR-0067 (accepted by project maintainers on 2026-11-28) states:

> “This form was settled at acceptance on 2026-11-28; the draft's word ‘optional’ contradicted its own rationale.”

That quotation is from the accepted ADR, **not** the original owner's verbatim response. The plan's closure requirement specifically asks for the owner's answer; the original reply was not recoverable from the readable session snapshots. Parent disposition is required: confirm that the accepted ADR quotation satisfies the intent, or provide the original wording. Until then, the direct-quote evidence item remains open.

## 7. Isolation guard evidence

Executed python3 scripts/check_advisor_consultation.py --self-test && python3 scripts/check_advisor_consultation.py; exit code 0. The self-test printed each rejection:

- permission registration
- human-approval wait
- scheduler submission
- subagent construction
- plugin construction
- provider-tool construction
- writer permit
- approval-mode mutation
- sandbox mutation
- configuration mutation
- no-tools recursion exclusion
- interception before registry dispatch
- child registry exclusion
- advisor config is distinct from tool_advisor

The final guard output was advisor-consultation guard passed. The non-vacuity mutations include changing the advisor request from tools: None to tools: Some(Vec::new()), replacing the advisor interception name in execute_tool_calls_impl, injecting advisor registration into the child worker registry, and conflating the advisor config type with ToolAdvisorConfig. The self-test confirms each mutation is rejected.

## 8. Commands executed and results

Passing commands:

text
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib advisor
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib tool_batch
CARGO_BUILD_JOBS=2 cargo test -p codegg-config --lib advisor
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib absent_advisor_config_preserves_complete_provider_request_snapshot -- --nocapture
CARGO_BUILD_JOBS=2 cargo check -p codegg --lib
CARGO_BUILD_JOBS=2 cargo check --workspace --all-targets --locked
python3 scripts/check_advisor_consultation.py --self-test
python3 scripts/check_advisor_consultation.py
python3 scripts/check_approval_reviewer.py
python3 scripts/check_no_hardcoded_models.py
python3 scripts/check_provider_resilience_ownership.py
python3 scripts/check_provider_qualification.py
python3 scripts/check_comment_budget.py --bank
python3 scripts/check_comment_budget.py
rustfmt --edition 2021 src/advisor.rs src/agent/follow_up.rs src/agent/loop.rs src/agent/request_preparation.rs src/agent/tool_batch.rs src/lib.rs


Observed results: the advisor-filter run reported 194 passed, 0 failed, 4 ignored (this name filter also includes existing advisor/tool-advisor tests); the other focused test commands and workspace checks exited successfully. The comment-budget bank reported 1,555 files, 140,989 comment lines, 1,259,691 words, ratio 0.1337; the post-bank guard passed. The focused rustfmt command completed for the listed files.

Canonical quick verification was attempted:

text
CARGO_BUILD_JOBS=2 scripts/verify.sh quick


Result: exit 1 at cargo fmt --check --all; the only reported formatting diff was in crates/codegg-config/src/schema.rs:2002. That file was not changed by the scoped formatting command. The quick guard and workspace-check phases therefore did not complete as a single canonical run; the workspace all-target check and relevant focused guards were run separately and passed.

The TUI family was also run:

text
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --test tui_render -- --test-threads=1


Observed: 1,248 passed, 8 failed, 0 ignored. The failures match the documented baseline set and were left untouched: invariants::baseline::the_recorded_i4_baseline_is_exactly_what_the_harness_measures, invariants::vocabulary::the_recorded_hint_of_every_surface_is_what_it_renders, tui_panel_docking::a_docked_terminal_panel_accepts_typing_as_soon_as_it_loads, tui_panel_docking::a_live_loading_box_stays_open_instead_of_docking_frozen, tui_panel_docking::escaping_a_loaded_terminal_and_pressing_i_returns_to_input, tui_panel_docking::selecting_the_terminal_panel_leaves_a_live_shell_ready_for_typing, tui_panel_host_chrome::task_view_advertises_only_the_verbs_a_column_can_deliver, and tui_side_panels::walking_the_panel_list_loads_the_panel_it_lands_on.

Not run: a live-provider receipt. This validation used only the deterministic scripted backend and did not make a provider-backed invocation; no live success, unavailable-provider, cancellation, or rendered advisor-row receipt is available. Do not report one as passed.

## 9. Plan deviation, roadmap disposition, and remaining risks

The implementation plan's §12 asks for a one-line guard pointer in the subsystem roadmap. The roadmap was not edited under the explicit instruction to write only the closure file beneath plans/. Its current §8 already names scripts/check_advisor_consultation.py in verify.sh quick, so no pointer is missing on this tree and no technical invariant was weakened. The roadmap status table remains unchanged.

Remaining closure items:

- parent disposition for whether the formal ADR quote satisfies the owner-response requirement, or supply the exact original owner reply;
- obtain a configured-provider live receipt if required for M001 closure;
- resolve the schema.rs formatting difference in the owning workstream, then rerun canonical quick verification.

No out-of-scope fix was attempted for the eight TUI baseline failures or unrelated dirty-worktree changes.

## 10. Parent disposition (closure owner)

The three outstanding items in §1 are settled.

- **Canonical gate.** The only `quick` failure was formatting in
  `crates/codegg-config/src/schema.rs` — five hunks, all inside this milestone's own
  additions. The parent formatted that file with `rustfmt --edition 2021` and re-ran
  `CARGO_BUILD_JOBS=2 scripts/verify.sh quick` to completion: `QUICK_EXIT=0`,
  "Quick verification passed", after the full guard set and a workspace `cargo check`.
  `cargo fmt --all -- --check` is now clean.
- **`focus` quotation.** The owner's verbatim chat reply is not recoverable from the
  session records. The operative decision is ADR-0067's accepted text of 2026-11-28,
  which records the required-argument settlement and was accepted by the project
  maintainers. That is the decision of record; no further quotation is required, and
  this item is closed.
- **Live receipt.** Not obtained. No advisor provider is configured in this environment,
  which the parent confirmed against the configuration paths. It is recorded as not
  obtained, never as passed. Every scripted case in §4 stands on its own evidence.

**Disposition at the time of writing (superseded by §11):** M001 is conditionally closed. The implementation, the unit and
integration matrix, the isolation guard and the canonical gate are complete. The
live-provider receipt is the single item a configured deployment can still add.

## 11. Live receipt (2026-11-29)

**Obtained.** The single item §10 left to a configured deployment is discharged:
`receipts/20261129-live-receipt.md` records a session on the delivered tree against
`opencode_go/deepseek-v4.1-flash` — `/advisor` resolved live, three consultations served with
frontend elapsed times of 3.7 s, 4.3 s and 5.1 s, and the tool row rendered in both collapsed and
expanded states.

Two limits are recorded rather than glossed. The advisor's own usage is not observable on this
provider: a direct one-shot of the same model reports zero tokens, so `account_advisor_usage` adds
zero even though the path runs. And the served advice was not substantive in this run — two
self-referential refusals, then a provider tool-call echo in DSML markup, which is the artifact
class §8 records as a separate untouched finding. The receipt discharges the *observation* this
record required, not a claim that advice quality is adequate.

**Disposition:** M001 is **closed**. The implementation, the matrix, the isolation guard, the
canonical gate and the live-provider receipt are all in hand; the advice artifact is a named
follow-on owned by the roadmap, not by this milestone.
