# Provential surface corrections (A005)

Status: **active**. Registered 2026-12-07.
Repository baseline: `50f1b103c` on `feat/auto-20261128-eff72923`.

Source record: the owner's acceptance document
`/Users/davidbowman/projects/screenshots/current_issues.md`, whose four
**provential** items ask that a real run proves each surface rather than a
reading of the source. Two are met by a live lane; two are not, and the
residuals of the two agent-findings passes are folded in here so that one
package carries every claim this tree still owes.

Prior passes: `plans/implementation/agent-findings-corrective/001-p0-p3-corrections.md`
(A002), `.../002-second-report-reproduced-defects.md` (A003),
`.../003-third-report-corrections.md` (A004).

Applicable contracts: `architecture/tool.md` (result envelope),
`architecture/tui.md` (panel and focus), `architecture/session.md`
(transcript), `architecture/agent.md` (delegation).

## 0. What this pass covers

| Origin | Claim | State on this tree |
|---|---|---|
| Acceptance P3-a | bare `/skill` is refused | reproduces |
| Acceptance P3-b | the panel's skill rows are inert | reproduces |
| Acceptance P4 | a restored session cannot continue | reproduces |
| A004 #4 | `edit` emits a false "Did you mean" hint | reproduces, unfixed |
| A004 #5 | `tool_program` reports an expression error opaquely | reproduces, unfixed |
| A003 S11.2 | `read` on binary input names no remedy | reproduces, recorded |

## 1. Adjudication

### P3-a — the bare `/skill` form is refused

`crates/codegg-core/src/command_catalog.rs` declares the `skill`
descriptor's bare form with `argument_hint: "[name]"` and
`argument_required: true`. The same descriptor's description reads
"Inspect effective skills and shadowed alternatives (/skill [name])", and
`crates/codegg-tui/src/app/mod.rs::dispatch_builtin_slash_action`'s
`B::Skill` arm routes `("", _)` to
`crates/codegg-tui/src/commands/skills.rs::dispatch_skills`, which lists
the catalogue when the query is empty. The bracket in the hint and the
implemented bare route agree that the argument is optional; the catalog's
`argument_required: true` is the defect. The observable is
`accepted args: [name]` from
`crates/codegg-tui/src/app/mod.rs::finish_slash_resolution`.

### P3-b — the panel's skill rows are inert

`crates/codegg-tui/src/components/sidebar.rs` paints the `Skills` section
and registers it in the section ranges, but registers **no focus target**
for its rows: `SidebarFocusTarget` has no skill variant, and the rows are
never pushed into the focusable target list. A reader can therefore see
`Skills (12)` and cannot reach a skill from the panel by pointer or by
keyboard.

### P4 — a restored session cannot continue

**Proven.** The shared encoder refuses a request whose tool-call id is
empty, missing, or **already used**: `eggpool-wire`'s
`src/wire/adaptation.rs::validate_tools` requires
`calls.insert(call_id.to_owned())` to succeed for every tool-call block.
The lane's failure is exactly that refusal, reported by
`crates/codegg-providers/src/wire.rs::encode` as
`MalformedSourceRequest at tool_call.id`.

**Proven.** The persisted rows hold unique, well-formed ids
(`call_63146345e4f945b09ff37913` and neighbours in
`crates/codegg-core/src/session/message.rs`'s `toolCallID` field), so no
id is malformed in storage.

**Proven.** A fresh `/new` session in the same restarted client works, and
the restored session's own pre-restart turns worked. The defect is
therefore carried by the restored transcript and not by the client, the
daemon or the provider.

**Therefore.** The request the restored session sends carries the same
tool-call id twice, and the encoder refuses it. The two candidate sources
are the client's own provider context
(`crates/codegg-tui/src/app/mod.rs::build_provider_context`) and the
daemon's replay of the persisted transcript
(`src/core/daemon_commands.rs::persisted_provider_messages`). The hop that
duplicates them is captured by WP-D rather than assumed.

### A004 #4 and #5, and A003 S11.2

These three reproduced claims were adjudicated on the A004 and A003
baselines and carry no work package, so they are named here rather than
left in a record that claims a verdict and no repair.

- #4: `src/tool/edit.rs::nearest_line_hint` names a "closest" line with
  no similarity threshold, so a wrong suggestion reads as a real one.
- #5: `src/tool/tool_program.rs` surfaces `internal error: expected value
  at line 1 column 1` from the expression compiler instead of the
  compiler's own reason.
- S11.2: `src/tool/read.rs::ReadTool::execute` answers binary input with
  `stream did not contain valid UTF-8` and names no remedy, while the
  tool's own description promises one.

## 2. Objective

Make every provential surface reachable and every reproduced claim
repaired, so that the acceptance document's four provential items are met
by a live lane rather than by a reading.

## 3. Invariants that must not regress

- A surface a reader can see is a surface a reader can reach.
- A command's bare form behaves as its own description and its own
  implementation say it does.
- A tool that promises a remedy names it.
- A suggestion is offered only when it is close enough to be one.
- No guard is weakened and no test is removed, narrowed or ignored.

## 4. Work packages

### WP-A — the bare `/skill` form runs (P3-a)

`crates/codegg-core/src/command_catalog.rs` declares the `skill`
descriptor's bare form with `argument_required: false`, because the
argument is optional in the hint, in the description and in the dispatch.

Acceptance evidence: a test asserting the bare form is not
argument-required and that `/skill` with no argument dispatches the
catalogue listing.

### WP-B — a skill row is reachable from the panel (P3-b)

`crates/codegg-tui/src/components/sidebar.rs` gains a
`SidebarFocusTarget::Skill` variant, registers each painted skill row as
a target, and the activation opens that skill's report — the same report
`/skill <name>` opens.

Acceptance evidence: a test asserting a skill row is a focus target and
that activating it names the skill.

### WP-C — a suggestion needs a threshold; an error needs its reason (#4, #5)

`src/tool/edit.rs::nearest_line_hint` offers the closest line only when
it is within a similarity threshold, and otherwise names no line.
`src/tool/tool_program.rs` surfaces the expression compiler's own reason.

Acceptance evidence: a test asserting an unrelated match produces no
"Did you mean" hint, and a test asserting the expression error names the
expression rather than a JSON parse position.

### WP-D — a restored session continues (P4)

Capture the failing provider request at the wire boundary, name the hop
that carries the tool-call id twice, and repair it there: one restored
transcript, one tool-call id.

Acceptance evidence: a lane in which a restored session's new turn reaches
the provider, plus a regression test over the seam that repairs it.

### WP-E — a binary read names its remedy (S11.2)

`src/tool/read.rs::ReadTool::execute` names a remedy for a non-UTF-8
input, as its description promises.

Acceptance evidence: a test asserting the remedy is named.

## 5. Required verification

```bash
cargo test -p codegg --lib --locked
cargo test -p codegg-tui --lib --locked
python3 scripts/check_comment_budget.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
cargo fmt --check
scripts/verify.sh full
```

## 6. Acceptance criteria

- `/skill` with no argument lists the skills, and a panel skill row is a
  focus target that opens that skill.
- A restored session's new turn reaches the provider.
- Every reproduced claim above has a regression test.
- No comment-budget ceiling is raised, no guard weakened, no test removed.
- `scripts/verify.sh full` green on the closing commit.

## 7. Stop conditions

- A package needs a contract change in `architecture/` that this plan does
  not name.
- A fix would require weakening a guard or narrowing a test.
- The P4 duplication cannot be captured at the wire boundary with a
  bounded lane; then the defect is recorded with the capture that was
  achieved, and no speculative repair is written.

## 8. Closure evidence required

- A dated block per package in
  `plans/closure/agent-findings-corrective/004-status.md` naming the
  commit and the test that proves the fix.
- The P4 lane's receipt, naming the hop that carried the id twice.
- The registry row moved to `closing`, then `closed`, with the gate
  result.

## 9. Handoff notes

- The provential items are the acceptance document's own standard: a
  surface is proven by a run, not by a reading. Two of the four were
  already met, and the two that were not share a shape — a surface that
  is painted but not reachable.
- A frozen receipt and a live surface disagree in the same way: both are
  about what the reader can actually reach.
