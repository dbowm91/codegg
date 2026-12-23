# Advisor Consultation Milestone 002 — Operator surface and selection

Status: blocked — pending M001 closure (ADR-0067 was accepted 2026-11-28)

Repository baseline: `77f32ebed` on `feat/auto-20261126-cae46b00`; re-read the baseline
at handoff, because M001 will have moved the line it sits on.

Source roadmap:

- `plans/subsystems/advisor-consultation-roadmap.md` §7 M002, §8 cross-cutting, §10 risks

Long-term requirements:

- `plans/000-long-term-specification.md` §4.2 explicit ownership
- `plans/000-long-term-specification.md` §4.6 progressive disclosure
- `plans/000-long-term-specification.md` §28 observability
- `plans/000-long-term-specification.md` §4.4 frontends render projections
- `plans/001-terminology-and-domain-model.md` §10 provider terms
- `plans/001-terminology-and-domain-model.md` §16 frontend input terms

Applicable ADRs:

- ADR-0052 (accepted) — the daemon owns the command catalog and executes daemon-effect
  commands; a frontend dispatches only from a bounded declared set
- ADR-0067 (accepted, required by M001) — §"Security and reliability implications"
  makes forwarding disclosure a **requirement** of the surface milestone
- ADR-0049, ADR-0050 (accepted) — the advisor's effort is an ordinary reasoning selection
  and its capability record is the model's, not a new vocabulary

Primary class: capability, plus polish for the row affordances

## 1. Objective

The operator can see whether the advisor is on, which model it uses and what is forwarded,
can choose the model without editing YAML where the existing selection surface allows it,
and sees a truthful consultation row while it runs and after it returns.

## 2. Why this milestone is ready

Nothing here is handable yet, and the reasons are ordered rather than vague:

- **Open:** M001 must be closed first, because the surface has nothing to describe until a
  consultation and its configuration exist. ADR-0067 was accepted on 2026-11-28, so that
  transitive prerequisite is discharged and M001 alone gates this milestone.
- **Closed hard dependencies:** none otherwise. ADR-0052 is accepted and the catalog and
  its two guards already exist; the TUI already renders any tool.
- **Stable interface dependencies:**
  - the daemon-owned catalog — `crates/codegg-core/src/command_catalog.rs`, guarded by
    `scripts/check_command_catalog_ownership.py` and
    `scripts/check_frontend_action_set.py`;
  - the session-scoped selection surface —
    `crates/codegg-core/src/session/selection_catalog.rs` (its genericity is this
    milestone's read, not its assumption);
  - the tool row's inputs — `CoreEvent::ToolStarted` and `ToolCompleted`
    (`crates/codegg-protocol/src/core.rs:4859`, `:4867`);
  - the TUI's one cadence and one activity vocabulary —
    `tui::components::spinner` and `ActivityPhase`.
- **Operational:** a live receipt needs a configured advisor provider, the same dependency
  M001 carries.

## 3. Current implementation evidence

- **The row's channel exists and carries less than the reference does.**
  `ToolStarted` carries `tool_name`, `tool_id` and `arguments`
  (`crates/codegg-protocol/src/core.rs:4859-4866`); `ToolCompleted` carries
  `tool_id`, `output` and `success` (`:4867-4874`). **Neither carries the advisor
  model and neither carries a duration.** So two of the mcode row's four facts are
  available — the tool's identity and the `focus` argument, which is inside
  `arguments` — and two are not. Elapsed time is still obtainable **frontend-locally**
  by remembering when the `ToolStarted` envelope arrived; the model name is not
  obtainable at all without a protocol field, which roadmap §3 forbids.
- **The catalog is daemon-owned and already guarded.** ADR-0052 accepted 2026-10-24 put
  the catalog in `crates/codegg-core/src/command_catalog.rs`;
  `scripts/check_command_catalog_ownership.py` enforces that the daemon's catalog and
  the TUI's command surface are the same set and that no frontend holds a second catalog,
  and `scripts/check_frontend_action_set.py` enforces that the frontend's dispatchable
  set is declared, finite, closed over the catalog's frontend-effect forms, and carries no
  mutating disposition.
- **The recorded catalog counts are already stale at this baseline.** The root
  `codegg::core_daemon command_catalog_m007d` members record **161** commands and **42**
  frontend forms (`tests/core_daemon/command_catalog_m007d.inc:163` records "161
  commands, 167 forms"; `:187` is the 161-command assertion; `:562` and `:610`
  are the "42 forms are frontend effects" assertions) while the shipped catalog holds
  **159** and **40**. Four members
  fail for that reason alone, and they are **pre-existing** — the scoped tier cancels on
  first failure, so no earlier command in this line ran the root `core_daemon` family.
  Adding `/advisor` moves both numbers again, so this milestone either reconciles the
  recorded counts in the same change or stops and reports that the reconciliation is owned
  elsewhere. It may not deepen the gap silently.
- **The selection surface is a question, not an answer.**
  `crates/codegg-core/src/session/selection_catalog.rs` exists; whether it admits a
  second, independent selection (a model *and* its reasoning) for a helper that is not the
  turn's own model is exactly what M002 must read before it writes. M001 deliberately
  reads config only, so the shipped default stays the config file either way.
- **The TUI has one cadence and one vocabulary, and this milestone must not add a
  second.** `tui::components::spinner` holds the frame table (100 ms) and
  `ActivityPhase` is the one activity enum. A consultation row that ticks on its own
  timer, or a second "Consulting…" label outside `ActivityPhase`, is the defect the
  canonical TUI rules name — the indicator a user watches becomes slower than the one
  nobody looks at.
- **The advice is already a tool result.** `ToolCompleted.output` carries the bounded
  advice text, and the disclosure machinery for tool output already exists
  (`expanded: bool`, default collapsed, one line). So "expandable advice" is a
  **verification** item, not a build item: if the generic row already reveals it, M002
  changes nothing there and says so.
- **A per-consultation cancel does not exist and must not be invented.** The consultation
  ends on the turn's own cancellation (M001 §6). The row's hint must name the gesture that
  actually works — the turn stop — rather than a key this milestone would have to add to
  the keymap to make true.

Known gaps this milestone closes: the operator cannot see the advisor exists; cannot see
which model it uses; is not told that the whole conversation is forwarded; and a
consultation that takes four minutes looks like a hang.

## 4. Invariants that must not regress

1. **One catalog.** `/advisor` is one entry in the daemon-owned catalog. No second
   frontend-side list, and no command that a frontend executes but the catalog does not
   advertise.
2. **No new protocol variant for advisor-specific state.** The model name, the deadline and
   the forwarding fact are operator-surface state served by the catalog and by M001's
   configuration — not a new event, not a new DTO field, not a new response.
3. **One cadence, one activity vocabulary.** Elapsed time rides the existing 100 ms cadence
   and any state label is an `ActivityPhase` value. A second spinner, timer or free-form
   status string is a defect.
4. **Truthful affordances.** Every fact the row and the status surface state must be
   derived from something the daemon actually published. A row that says "consulting" after
   the consultation ended, or a hint naming a key that does nothing, is a defect of the
   same severity as a wrong result.
5. **Forwarding disclosure at the point of selection.** Choosing an advisor model shows
   that the conversation — including tool results — is sent to that provider. This is an
   ADR-0067 requirement, not copy.
6. **Selection never fabricates a model id.** A frontend offers what the daemon publishes
   and refuses what it does not; no compiled-in model list (see
   `scripts/check_no_hardcoded_models.py`).
7. **Absent config stays invisible.** With no advisor configured, neither the row
   affordances nor the command's status claim an advisor exists. `/advisor` reports off.
8. **No authority moves.** The command is a read of configuration plus, if the selection
   surface is generic, one ordinary session selection. It grants no capability and changes
   no approval or sandbox state.

## 5. Scope

### In scope

- One `advisor` catalog entry with its read form and, conditionally, its selection form.
- The operator-visible status: on/off, the configured advisor model, the forwarding notice,
  and the bounds (deadline, per-turn cap) as facts rather than as an offer.
- The session-scoped selection **only if**
  `crates/codegg-core/src/session/selection_catalog.rs` is generic enough to carry it;
  otherwise a recorded stop.
- The consultation row: the `focus` text as the row's target, elapsed time from the
  already-arriving events on the existing cadence, and a limit hint that names the turn
  stop.
- Verification that the advice's disclosure already works, and no change if it does.
- Reconciling the stale `command_catalog_m007d` counts, or the recorded stop.
- `docs/tui.md` and `architecture/tui.md`.

### Explicitly out of scope

- Any change to the consultation itself: its input, projection, prompt, bounds defaults,
  accounting, cancellation or failure shapes. Those are M001 and are closed by the time
  this milestone opens.
- A protocol field or event carrying the advisor model, the deadline, or the elapsed time
  to a frontend. The row's model label is therefore **not** delivered; §13 records it as a
  named limitation with its reason.
- A per-consultation cancel gesture, or any new key binding.
- A configuration editor. The global default is the config file; if the selection surface
  is not generic, changing it stays a file edit and that is recorded rather than worked
  around.
- Editing `plans/000-`, `001-`, `002-` or any accepted ADR.
- Any touch of `src/tool_advisor/` or `[tool_advisor]`.

## 6. Required production changes

### Core/domain

One catalog entry. Its **kind** is the decision this milestone makes from the existing
kinds, not a new one: a status read whose answer the daemon already holds is a
daemon-effect form only if the daemon must execute it, and a selection write is a
daemon-effect form because the daemon owns session state. The plan does not pre-empt that
classification — §7 work package B requires the implementer to read the catalog's own kind
vocabulary and record the choice with the reason, and the two guards must stay green
whichever way it lands.

### Storage and migrations

None, unless the session-selection surface requires one — and that is a stop condition, not
a scope extension. The advisor's *global* selection stays in configuration.

### Protocol and DTOs

None. This is a load-bearing constraint, not an omission: the row cannot show the advisor's
model because `ToolStarted` publishes no display metadata and `ToolCompleted` publishes
no duration (`crates/codegg-protocol/src/core.rs:4859-4874`). The alternative — a new
field on an existing event — is a protocol change the roadmap's §3 refuses, so the
limitation is **recorded** instead of smuggled in as a "small" field.

### Runtime and concurrency

Nothing on the consultation path. The surface reads M001's configuration through the
existing resolution function so that the status it prints and the refusal M001 performs
cannot disagree; a second resolution implementation is the defect to avoid.

### Frontend or operator surface

- `/advisor` in the TUI: with no argument, the status the catalog serves (off, or the
  resolved provider/model, the deadline, the per-turn cap, and the forwarding notice); with
  a model argument, the selection write **if** work package C lands.
- The consultation row's target text: the `focus` value the model passed, which is
  already inside `ToolStarted.arguments`. This is the one new piece of derivation and it
  must degrade honestly — a call with no readable focus shows the tool name alone, not an
  empty target.
- Elapsed time: recorded frontend-locally when the `ToolStarted` envelope arrives and
  rendered on the existing cadence. It is a measurement of what the frontend observed, and
  the copy must not imply the daemon reported it.
- The limit hint names the turn stop. It must not name a key that cancels only the
  consultation, because no such key exists.

### Security and authorization

- The forwarding notice is a requirement (ADR-0067). It appears where the model is chosen
  and where the status is read, because a user who turns the advisor on and never reads the
  status has still consented to sending the conversation somewhere.
- The selection write, if it lands, is authorized as an ordinary session-scoped selection
  under the existing policy — not as a new capability, and not as an operator-only bypass.
- No message content reaches any surface this milestone adds. The status surface names a
  model and numbers; it never names what was discussed.

### Documentation and static guards

- `docs/tui.md` — the command, its forms, and what the row shows and does not show.
- `architecture/tui.md` — the row's affordances and the frontend-local elapsed
  measurement, so the next reader does not mistake it for a published field.
- `scripts/check_command_catalog_ownership.py` and
  `scripts/check_frontend_action_set.py` stay green, and both are the mechanical proof
  that this milestone did not add a second catalog or an undeclared action.
- `tests/core_daemon/command_catalog_m007d.inc` — the recorded counts are reconciled in
  the same change (see §10), with the four pre-existing failing members named in the
  closure record either way.
- Comment budget: bank rather than delete.

## 7. Ordered work packages

### Work package A — Read the three surfaces before writing any of them

Intent: three questions decide the milestone's shape, and guessing any of them produces a
surface that lies.

Required changes: none; this package produces a written finding.

Acceptance evidence: a finding that answers, each with a file and a line:

1. What kind vocabulary does `crates/codegg-core/src/command_catalog.rs` actually offer,
   and which existing kind fits a status read and a session-scoped selection write?
2. Is `crates/codegg-core/src/session/selection_catalog.rs` generic over *what* is being
   selected, or is it shaped for the turn's model? This is work package C's gate.
3. Does the generic tool row already disclose the advice text, and does it already carry
   the `focus` argument into the rendered target? If not, what is missing?

If (2) answers "not generic", C is cancelled by this package and recorded — not forced.

### Work package B — The catalog entry

Intent: one command, daemon-owned, guard-clean.

Required changes: the `advisor` entry with its form(s) per work package A's answer, its
capability, and its authorization path; the TUI dispatch for the forms it declares.

Acceptance evidence: `python3 scripts/check_command_catalog_ownership.py` and
`python3 scripts/check_frontend_action_set.py` pass; the catalog's own count assertion
matches the shipped count; `/advisor` with no argument prints off when nothing is
configured and the resolved model when it is; an unknown model argument refuses with a
typed message rather than storing it.

### Work package C — Session-scoped selection (conditional)

Intent: choose the advisor model without editing YAML, only if the existing surface is
already generic.

Required changes: the selection write through the existing surface, with the forwarding
notice shown at the moment of choice.

Acceptance evidence: a selection survives a session reload; an unresolvable value is
refused before it is stored; the notice is rendered in the choosing surface (a rendered-row
test, not a constant); and — if this package is cancelled — the closure record states which
evidence cancelled it and what the operator does instead.

### Work package D — The row's affordances

Intent: a four-minute consultation must not look like a hang, and the row must not claim
what it cannot know.

Required changes: the `focus`-as-target derivation with its honest degradation, the
frontend-local elapsed measurement on the existing cadence, and the limit hint naming the
turn stop.

Acceptance evidence: a rendered-row test for a call with a focus, a call without one, and a
call whose focus is empty; a test that elapsed advances only while the call is outstanding
and stops at completion; a test that the hint text names a gesture that exists; and an
assertion that no second cadence or activity label was introduced.

### Work package E — Documentation and the counts

Intent: the record agrees with the product.

Required changes: `docs/tui.md`, `architecture/tui.md`, and the
`command_catalog_m007d` recorded counts.

Acceptance evidence: the four previously failing members pass, or the closure record names
them as owned elsewhere with the reason; the docs' claims name files and symbols that
exist; `python3 scripts/check_comment_budget.py` passes.

### Work package F — Live receipt and closure

Intent: the surface is proved on a running build, not in a unit test alone.

Required changes: the receipt, captured per the repository's proven tui-test recipe.

Acceptance evidence: a stored transcript showing `/advisor` reporting off, then
configured; a real consultation row with its focus and elapsed; and the advice revealed by
the existing disclosure. If no advisor provider is configured in the environment, the
receipt records that the success path was **not** obtained — never as passed.

## 8. Failure, cancellation, restart, and contention semantics

- **Partial failure.** A status read that cannot resolve the configured model says so and
  distinguishes "not configured" from "configured but unresolvable", because the operator's
  next action differs.
- **Duplicate delivery.** Two selection writes in a row: the second is an ordinary
  selection, and the surface shows the stored value that the daemon confirms rather than
  the value it sent.
- **Process restart.** The status is derived from configuration on every read, so a
  restart cannot leave it stale. A session-scoped selection, if it lands, is durable by the
  existing mechanism and needs no new reconciliation.
- **Cancellation races.** Stopping a turn while a consultation runs ends the consultation
  (M001). The row must then show completion or failure — never a permanent "consulting"
  state. That transition is asserted, because it is the one a frontend gets wrong.
- **Stale generations.** None added: the surface reads configuration and, conditionally,
  one session selection. It holds no cursor and no revision of its own.
- **Concurrent callers.** Two sessions reading the status see their own selection; the
  global default is the same for both. The status must not present a session selection as
  if it were the global one.

## 9. Compatibility and migration

- **Backward compatible.** With no `[advisor]` block, `/advisor` reports off and no row
  affordance appears for any other tool. The catalog gains one entry; no existing entry's
  kind, capability or effect changes.
- **No migration.** No storage change on the planned path. A selection surface that would
  require one is a stop condition.
- **Protocol negotiation.** None; the milestone publishes nothing new.
- **Removal criteria.** Deleting the catalog entry and the row derivation returns the
  product to M001's shape, which is itself the baseline plus a tool. Nothing durable
  depends on the surface.

## 10. Required tests

### Focused unit tests

- The status formatter: off, configured-and-resolved, configured-but-unresolvable.
- The focus-as-target derivation: present, absent, empty, and over-long (bounded, not
  clipped mid-escape).
- The elapsed measurement: starts at the event, advances on the cadence, freezes at
  completion.

### Integration tests

- `/advisor` through the daemon: the status read, and the selection write if it lands.
- The catalog count assertion, reconciled.
- A consultation driven end to end with the scripted backend, asserting the row's target
  and elapsed derivation from the real event pair.

### Restart and recovery tests

- A selection (if it lands) survives a session reload.
- A restart with the advisor configured reports the same status.

### Contention and cancellation tests

- The row's transition to completed/failed when a turn is stopped mid-consultation, with a
  bound on how long the row may keep saying "consulting".
- Two sessions with different selections each read their own.

### Security and negative tests

- The forwarding notice is rendered in the choosing surface (a rendered-row assertion, not
  a string constant's presence in a file).
- An unresolvable model argument is refused and stores nothing.
- `python3 scripts/check_no_hardcoded_models.py` passes: the offered values come from the
  daemon, not from a compiled list.

### Migration and compatibility tests

- The absent-config status and the byte-identity of the catalog minus one entry.
- `/advisor` coexisting with `/tool-advisor`-style commands without either shadowing
  the other's dispatch.

## 11. Required verification commands

```bash
# narrow first
cargo test -p codegg --lib advisor
cargo test -p codegg --lib command_catalog
cargo test -p codegg --test core_daemon -- command_catalog_m007d
cargo test -p codegg-tui --lib advisor
cargo test -p codegg-tui --test tui_render

# static guards this surface must not break
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_frontend_action_set.py
python3 scripts/check_no_hardcoded_models.py
python3 scripts/check_comment_budget.py

# canonical sanity
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
```

Do not claim a command in the closure record that was not actually run. The unfiltered
`tui_render` family has eight pre-existing failures at `77f32ebed`; run it and report
the observed counts rather than asserting it green.

## 12. Documentation updates

- `docs/tui.md` — `/advisor`, its forms, what the row shows, and what it deliberately
  does not show.
- `architecture/tui.md` — the frontend-local elapsed measurement and why the model name
  is not on the row.
- The configuration catalogue — cross-reference from `[advisor]` to `/advisor`.
- `tests/core_daemon/command_catalog_m007d.inc` — the reconciled counts.
- No change to `plans/000-`, `001-`, `002-` or any accepted ADR.

## 13. Acceptance criteria

1. `/advisor` with no argument reports, for a configured turn, the resolved
   `provider/model`, the deadline, the per-turn cap, and a statement that the whole
   conversation including tool results is sent to that provider.
2. `/advisor` reports off — without claiming anything else — when no advisor is
   configured.
3. If a session-scoped selection landed: choosing a model stores it, shows the forwarding
   notice at the moment of choice, survives a reload, and an unresolvable value is refused
   and stores nothing. If it did not land, the closure record names the surface that
   prevented it and what the operator does instead, and no half-built selection exists.
4. A live consultation's row shows the `focus` text as its target and an elapsed time
   derived from the observed events, and both degrade honestly when absent.
5. The row never remains in a consulting state after the consultation has completed,
   failed, or been cancelled by a turn stop.
6. No second cadence, spinner, or free-form activity label was introduced, and no new
   protocol variant, event or field exists in the diff.
7. Both catalog guards pass, and the `command_catalog_m007d` recorded counts match the
   shipped catalog — or the closure record names the four members as owned elsewhere with
   that owner identified.
8. The advice remains revealed by the existing tool-output disclosure; if it was already,
   the closure record says so and shows the rendered evidence.
9. A live receipt exists showing the status read and a real consultation row, and states
   plainly which of its steps were not obtained.

## 14. Stop conditions

Stop and report rather than improvise when:

- **The session-selection surface is not generic**
  (`crates/codegg-core/src/session/selection_catalog.rs` is shaped for the turn's model,
  not for a second selectable subject). Cancel work package C and report the shape found.
  Do not widen that surface, and do not build a second selection store.
- **The catalog has no kind that fits** a read-only status surface or a session-scoped
  selection write without inventing a variant. Report; adding a kind is a decision for
  ADR-0052's owner, not a detail of this plan.
- **The stale catalog counts cannot be reconciled inside this change.** The four
  `command_catalog_m007d` members may be owned elsewhere; report who owns them rather
  than editing a recorded count to whatever makes the suite pass.
- **The row's affordances would need a protocol field.** They may not have one. Record the
  limitation and deliver the rest; do not add an event, a field, or a side channel.
- **M001's resolution function cannot be reused** for the status, so the surface and the
  refusal would disagree. Report; two resolution implementations is the defect.
- **A gesture would have to be invented** — a per-consultation cancel key, a second hint
  vocabulary, a new chord. Report and leave the affordance out.
- **Scope would grow back into M001** — the consultation, its bounds, its prompt, its
  accounting or its cancellation. That line is closed by the time this opens.
- **Repository evidence contradicts an invariant** in §4 or a canonical requirement.

## 15. Closure evidence required

The closure record at `plans/closure/advisor-consultation/002-status.md` must contain:

- work package A's three findings, each with a file and a line;
- the delivered diff's shape, and the catalog entry's kind with the reason it is that kind;
- the disposition of work package C — landed, or cancelled with the evidence that
  cancelled it and the operator's alternative;
- the exact commands run and their observed results, including the unfiltered
  `tui_render` counts and the four `command_catalog_m007d` members' state;
- the rendered evidence for the forwarding notice and for the row's target/elapsed, not a
  source excerpt claiming them;
- the live receipt, with its not-obtained steps named;
- the named limitation: the advisor's model is **not** on the row, because
  `ToolStarted`/`ToolCompleted` publish no field for it and a protocol change is out of
  scope;
- any deviation, recorded with its reason, including whether it weakened an invariant (it
  may not).

## 16. Handoff notes

- **Serial writers.** `crates/codegg-tui/src/commands/workspace_view.rs` and
  `crates/codegg-tui/src/runtime/command_dispatch.rs` are shared with the TUI command
  lines. Do not run a second writer against them concurrently. The catalog itself
  (`crates/codegg-core/src/command_catalog.rs`) is single-writer by nature.
- **The counts are a trap.** Reconciling `command_catalog_m007d` means changing a
  recorded expectation **after** establishing the shipped count is right — not after
  establishing the test is red. Establish which number is wrong first; the shipped 159/40
  and recorded 161/42 mismatch was already present at `77f32ebed`.
- **Comment budget.** New comments count.
- **Pre-existing reds, out of scope.** The eight `tui_render` failures and the four
  `command_catalog_m007d` members. Do not repair the eight; the four are this
  milestone's reconciliation decision, not a licence to edit numbers until green.
- **Build cost.** `CARGO_BUILD_JOBS=2 scripts/verify.sh quick` is slow; run the narrow
  tests first.
- **Environment.** Rust 1.89+, edition 2021. Never `--all-features` for a workspace
  sweep.
- **Live receipt mechanics.** The proven recipe is `tui-test --session r open` followed by
  `submit "exec <binary>"`; submitting the binary directly leaves a canonical-mode tty
  with no alternate screen. Dismiss the startup dialog before typing, and re-enter INSERT
  after each command — the composer is Normal mode after a command runs.
