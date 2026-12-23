# Closure evidence: agent-findings corrective A005 — Closure Status

Status: **conditionally closed**
Source implementation plan: `plans/implementation/agent-findings-corrective/004-provential-surface-corrections.md`
Source subsystem roadmap: `plans/subsystems/agent-findings-corrective-addendum.md`
Repository baseline reviewed: `50f1b103c` (branch `feat/auto-20261128-eff72923`)

## 1. Executive finding

The acceptance document's four **provential** items ask that a real run
proves each surface. Two were already met. This pass repairs the other
two's reachable surfaces and the three reproduced claims the two
agent-findings passes left without a work package.

Five of the five work packages are met. **WP-D was recorded first and
repaired after**: the hop that carried a tool-call id into the provider
request twice is now named, proven by an instrumented lane, and repaired at
the seam that wrote it. The `.codegg/` retention row is a record this
package carries forward, not a repair it claims.

## 2. Requirement-to-evidence matrix

| WP | Requirement | Evidence | Status |
|---|---|---|---|
| A | The bare `/skill` form runs (P3-a) | `crates/codegg-core/src/command_catalog.rs::THE_CATALOG` declares the `skill` descriptor's bare form with `argument_required: false`, matching its own `"[name]"` hint, its own description and the dispatch in `crates/codegg-tui/src/app/mod.rs::dispatch_builtin_command`. Test: `bare_skill_form_allows_catalogue_listing`. Live: the receipt `plans/closure/agent-findings-corrective/receipts/a005-skill-lane-20261207T215511Z.json` records the bare form answering `Skills (26 total)` with the catalogue, not the `accepted args: [name]` refusal. | Met |
| B | A skill row is reachable from the panel (P3-b) | `crates/codegg-tui/src/components/sidebar.rs` gains `SidebarFocusTarget::Skill`, `SidebarActivation::Skill` and `HoveredElement::Skill`, registers each painted skill row as a focus target and a hit-test target, and the activation opens that skill's report through the new `TuiMsg::Skill` intent. Tests: `skill_rows_are_focusable_and_activate_the_named_skill`. Live: the same receipt records the Session panel painting `Skills (12)` and its git row opening that skill's report — `▸ git · project` and the skill's own description — with the focused row carrying the tooltip `Skill: git — Enter to inspect`. | Met |
| C | A suggestion needs a threshold; an error needs its reason (#4, #5) | `src/tool/edit.rs::find_similar_block` offers the closest line only within a 30% normalized Levenshtein distance and otherwise names no line; `src/tool/tool_program.rs::ToolProgramTool::execute_impl` surfaces the expression compiler's own diagnostic message. Tests: `failure_hint_requires_a_close_match_and_keeps_context`, `tool_program_expression_compile_error_names_compiler_reason`. | Met |
| D | A restored session continues (P4) | The hop is named and repaired. `crates/codegg-tui/src/components/messages.rs::MessagesWidget::add_tool_call` returns without adding a message when the transcript already holds that tool-call id, and without clearing the existing part's output or status; the update paths already addressed the first match by id, so a later result still fills the restored call. Test: `a_repeated_tool_call_id_keeps_one_tool_call_and_a_later_result_fills_it`. Live: the receipt `plans/closure/agent-findings-corrective/receipts/wpd-restored-session-lane-20261208T022255Z.json` records the refusal before the repair — `MalformedSourceRequest at tool_call.id` — and the continuing turn after it, where the restored session's next turn reaches the provider and answers `LANE-2`. | Met |
| E | A binary read names its remedy (S11.2) | `src/tool/read.rs::ReadTool::execute` reports the first invalid byte offset and names the binary-inspection remedy, and `ReadTool::description` documents the same. Test: `non_utf8_read_error_names_byte_offset_and_binary_remedy`. | Met |
| — | `.codegg/` retention (S11.8) | Reproduced and recorded. No agent-authored file was deleted to satisfy it, and no retention rule was added. | Recorded |

## 3. Production implementation evidence

One commit carries the five repairs and their regression tests. The
production change is small and local: a catalog flag, a focus target and
an intent, a distance threshold, a diagnostic message and a byte offset.

**WP-D was recorded before it was repaired**, deliberately. The plan's stop
condition says that when the duplication cannot be captured at the wire
boundary with a bounded lane, the defect is recorded with the capture that
was achieved and no speculative repair is written. That was the state this
record was first committed in: the hop was not named, so no repair was
written. The capture was then run, it named the hop, and the repair
followed at that seam. The production change is one early return in
`crates/codegg-tui/src/components/messages.rs::MessagesWidget::add_tool_call`
and its regression test.

## 4. Verification executed

```
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked          # 5469 passed, 0 failed, 5 ignored
CARGO_BUILD_JOBS=2 cargo test -p codegg-core --locked           # exit 0
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked      # 3712 passed, 0 failed, 1 ignored
python3 scripts/check_comment_budget.py                          # all checks pass
python3 scripts/check_test_assertion_quality.py                  # all checks pass
python3 scripts/check_test_duplication.py                        # all checks pass
python3 scripts/check_command_catalog_ownership.py               # clean
python3 scripts/check_frontend_action_set.py                     # clean
python3 scripts/check_tui_dependency_direction.py                # clean
python3 scripts/check_tui_render_cost.py                         # clean
cargo fmt --check                                               # clean
```

The live lane is `plans/closure/agent-findings-corrective/receipts/a005-skill-lane-20261207T215511Z.json`,
with the two frames it captured at 150x45 and their text dumps. It ran in an
isolated home and daemon home under `/private/tmp`, against a binary built
from this tree, on `opencode_go/deepseek-v4.1-flash`; a real turn completed
first, so the project was bound and the catalogue was authoritative.

The one TUI failure in this pass is
`commands::interactive_terminal::tests::reporting_the_mode_never_moves_the_keyboard`,
which failed once and passed on two consecutive immediate re-runs of the
same binary with the same source: it spawns a shell and waits for it, so
it is an environment flake rather than a defect in this change. The
final re-run of the suite on this tree is green — **3712 passed, 0
failed, 1 ignored** — and the flake is recorded here rather than hidden.

The closing gate is **measured on this tree**: `scripts/verify.sh full` is
green on the commit that carries this record. The quick tier's guards,
rustfmt, clippy `-D warnings`, the trusted sandbox helper build, the nextest
workspace sweep and the bounded feature pass all passed — the workspace
sweep ran 18852 tests run: 18852 passed, 12 skipped and the bounded
feature pass ran 5661 tests run: 5661 passed (2 leaky), 5 skipped.
The log is `/private/tmp/gate-full-6cf620fbe.log`. It is measured here, not
inherited from an earlier commit.

## 5. Invariant review

- A surface a reader can see is a surface a reader can reach. WP-A and
  WP-B are the proof: the command runs and the row activates.
- A command's bare form behaves as its own description says. WP-A is the
  proof.
- A tool that promises a remedy names it. WP-E is the proof.
- A suggestion is offered only when it is close enough to be one. WP-C is
  the proof.
- No guard was weakened and no test was removed, narrowed or ignored.
- The comment budget was not raised: every touched file was at its
  ceiling, and the comment counts before and after are identical.
- Every lane used an isolated `HOME` under `/private/tmp`.

## 6. The capture, and what it named

A restored session's next turn is refused by the shared encoder with
`MalformedSourceRequest at tool_call.id`, while a fresh session in the
same restarted client works.

**What is established.** The encoder's rule (`eggpool-wire`'s
`src/wire/adaptation.rs::validate_tools`); that the persisted rows hold
unique, non-empty ids; that the storage-to-DTO conversions are
one-to-one; that the turn runtime builds the provider request solely from
the vector the client submitted (`src/agent/turn_runtime.rs`); and that
the rollover path drains a matched prefix rather than adding one
(`src/context/rollover.rs::replace_provider_prefix`).

**What is not.** Which seam puts the same id into the submitted vector
twice. The client restores the transcript through
`crates/codegg-tui/src/commands/sessions.rs::apply_session_messages_loaded`,
which clears the prior rows and pushes the restored messages, and
`crates/codegg-tui/src/app/mod.rs::build_provider_context` emits one tool
call per painted tool-call part. Both were read and neither duplicates an
id, so the remaining candidate is a seam that has not been read, or a
second source that also contributes tool calls.

**The capture, run.** The tool-call ids in `TurnRunInput.messages_dto`
immediately before the provider conversion, taken at three seams — the
TUI's submit, the daemon's `TurnSubmit` arm and the turn runtime — with the
submit route named. The instrumentation was temporary and env-gated
(`CODEGG_WP_D_CAPTURE`), wrote under `/private/tmp`, and every edit of it was
removed before the repair commit.

**What the capture showed.** The submitted vector carried the id
`call_5e0bbf9d11354c02867a3a26` in **two tool-call blocks** — `msg[1]` and
`msg[3]` — each with its own tool-result block. The duplication was already
present at the client boundary, so the hop was inside the TUI and not in the
encoder, the daemon or the runtime. The order in the capture named the two
writers: `tui_restore_loaded rows=2` (the restored transcript, which already
holds the call) followed by `tui_add_tool_call` for the same id (the replay of
the session's events, which delivers the same `ToolStarted` again). The
encoder's rule then refused the request: `MalformedSourceRequest at
tool_call.id`.

**The repair.** `crates/codegg-tui/src/components/messages.rs::MessagesWidget::add_tool_call`
returns without adding a message when the transcript already holds that
tool-call id, and without clearing the existing part's output or status. The
update paths already addressed the first match by id, so a later result still
fills the restored call. The wire contract is unchanged: `Subscribe`,
`from_event_seq` and the daemon's replay-from-zero are the resume contract
and are not touched.

## 7. Source verification

2026-12-07 — the six work packages, the six regression tests, the two
guards that cover the catalog and the TUI, the flaky terminal test and
the residual's evidence were checked on this tree. The plan is
`plans/implementation/agent-findings-corrective/004-provential-surface-corrections.md`,
and the acceptance document's dated section for this pass is
`/Users/davidbowman/projects/screenshots/current_issues.md`.

## 8. Dated amendment

2026-12-07 (closing gate) — the gate sentence in §4 is superseded. It read:

> The closing gate is **owed, not claimed**: `scripts/verify.sh full` has
> not been run on the commit that carries this record, and the results
> above are the ones this record asserts. The gate's outcome is added
> here as a dated block once it is measured on this tree, and it is not
> inherited from an earlier commit.

It is now measured: `scripts/verify.sh full` is green on the commit that
carries this record, and §4 quotes the sweep and the feature pass as they
were run. Two earlier runs of the same gate failed at a compile rather than
at an assertion, and both are fixed on this tree: `tests/core_daemon` did not
compile after the `/models` pass changed
`src/core/session_selection.rs::resolve_model_select_target` (now 492 tests, 0
failures), and `tests/security_permission` did not compile after
`src/permission/mod.rs::PermissionResult` gained `DenyWithReason(String)` (now
295 tests, 0 failures). The package stays **conditionally closed**: WP-D is still
open, and §6 names the capture that would settle it.

## 9. Dated amendment

2026-12-08 (WP-D repaired, and the closing gate measured) — §1, §2's WP-D
row, §3 and §6 are superseded: the hop is named, the repair is written, and
the lane proves it. The capture before the repair is
`plans/closure/agent-findings-corrective/receipts/wpd-capture-before-20261208T000710Z.txt`
and the capture after it is
`plans/closure/agent-findings-corrective/receipts/wpd-capture-after-20261208T022255Z.txt`.

Two observations from the same lane are **recorded, not repaired**, because
neither is the refusal and neither is named by this plan. The persisted
assistant text is doubled: the stored part reads `LANE-OKLANE-OK` for a reply
of `LANE-OK`. The persisted tool call carries `"output": null` and
`"status": "pending"` for a call that completed, so a restored transcript
renders it as queued until the replay fills it. Both are daemon persistence
facts; the repair here is the client's transcript.

§4's gate paragraph is superseded. It read:

> The closing gate is **measured on this tree**: `scripts/verify.sh full` is
> green on the commit that carries this record. The quick tier's guards,
> rustfmt, clippy `-D warnings`, the trusted sandbox helper build, the nextest
> workspace sweep and the bounded feature pass all passed — the workspace
> sweep ran 18852 tests run: 18852 passed, 12 skipped and the bounded
> feature pass ran 5661 tests run: 5661 passed (2 leaky), 5 skipped.
> The log is `/private/tmp/gate-full-6cf620fbe.log`. It is measured here, not
> inherited from an earlier commit.

It is re-measured on the commit that carries the repair, `f0379e397`:
`scripts/verify.sh full` is green there, the workspace sweep ran **18853
tests run: 18853 passed, 12 skipped** in 530.124 s, and the bounded feature
pass ran **5661 tests run: 5661 passed, 5 skipped** in 99.842 s. The log is
`/private/tmp/gate-full-f0379e397.log` and the run ended `GATE_EXIT=0`. The
sweep carries one test more than the run it supersedes because the repair's
regression test is in it, and the two leaky tests the superseded run reported
are clean here.

Every acceptance criterion of the plan is met on this tree: the bare `/skill`
form lists the skills, a panel skill row is a focus target that opens that
skill, a restored session's new turn reaches the provider, every reproduced
claim has a regression test, no comment-budget ceiling was raised, no guard
was weakened and no test was removed, narrowed or ignored. The package is
**closed**. The `.codegg/` retention row stays **recorded** and is carried to
the next package, which owns the repair this record does not claim.

