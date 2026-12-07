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

Five of the six work packages are met. **WP-D is not**: a restored session
still cannot continue, and the hop that carries a tool-call id into the
provider request twice is not established. The defect is recorded with
the evidence that narrows it and with the capture that would settle it;
no speculative repair was written, which is what the plan's own stop
condition requires.

## 2. Requirement-to-evidence matrix

| WP | Requirement | Evidence | Status |
|---|---|---|---|
| A | The bare `/skill` form runs (P3-a) | `crates/codegg-core/src/command_catalog.rs::THE_CATALOG` declares the `skill` descriptor's bare form with `argument_required: false`, matching its own `"[name]"` hint, its own description and the dispatch in `crates/codegg-tui/src/app/mod.rs::dispatch_builtin_command`. Test: `bare_skill_form_allows_catalogue_listing`. Live: the receipt `plans/closure/agent-findings-corrective/receipts/a005-skill-lane-20261207T215511Z.json` records the bare form answering `Skills (26 total)` with the catalogue, not the `accepted args: [name]` refusal. | Met |
| B | A skill row is reachable from the panel (P3-b) | `crates/codegg-tui/src/components/sidebar.rs` gains `SidebarFocusTarget::Skill`, `SidebarActivation::Skill` and `HoveredElement::Skill`, registers each painted skill row as a focus target and a hit-test target, and the activation opens that skill's report through the new `TuiMsg::Skill` intent. Tests: `skill_rows_are_focusable_and_activate_the_named_skill`. Live: the same receipt records the Session panel painting `Skills (12)` and its git row opening that skill's report — `▸ git · project` and the skill's own description — with the focused row carrying the tooltip `Skill: git — Enter to inspect`. | Met |
| C | A suggestion needs a threshold; an error needs its reason (#4, #5) | `src/tool/edit.rs::find_similar_block` offers the closest line only within a 30% normalized Levenshtein distance and otherwise names no line; `src/tool/tool_program.rs::ToolProgramTool::execute_impl` surfaces the expression compiler's own diagnostic message. Tests: `failure_hint_requires_a_close_match_and_keeps_context`, `tool_program_expression_compile_error_names_compiler_reason`. | Met |
| D | A restored session continues (P4) | The rule is established and the hop is not. `eggpool-wire`'s `src/wire/adaptation.rs::validate_tools` refuses a request whose tool-call id is missing, empty, **or already used** — `calls.insert(call_id.to_owned())` must succeed for every tool-call block — so the failing request carries one id twice. The persisted rows hold unique ids; the DTO conversions are one-to-one; the turn runtime builds the provider request solely from the submitted vector; the rollover path drains a matched prefix rather than adding one. The hop is therefore inside the client's restored transcript, and the specific seam that carries it twice is **not yet named**. | **Not met — recorded** |
| E | A binary read names its remedy (S11.2) | `src/tool/read.rs::ReadTool::execute` reports the first invalid byte offset and names the binary-inspection remedy, and `ReadTool::description` documents the same. Test: `non_utf8_read_error_names_byte_offset_and_binary_remedy`. | Met |
| — | `.codegg/` retention (S11.8) | Reproduced and recorded. No agent-authored file was deleted to satisfy it, and no retention rule was added. | Recorded |

## 3. Production implementation evidence

One commit carries the five repairs and their regression tests. The
production change is small and local: a catalog flag, a focus target and
an intent, a distance threshold, a diagnostic message and a byte offset.

**WP-D produced no production change**, deliberately. The evidence that
would justify a repair — the hop — is absent, and a repair at either
candidate seam would be a guess about which side owns the transcript.
The plan's stop condition says exactly this: the defect is recorded with
the capture that was achieved, and no speculative repair is written.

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

## 6. The residual, and the capture that would settle it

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

**The capture.** The tool-call ids in `TurnRunInput.messages_dto`
immediately before the provider conversion, together with the submit
route the failing turn used. That is one instrumented lane, not a reading.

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

