# Advisor Consultation Roadmap

Status: closed 2026-11-29 — M001, M002 and M003 closed; the live-provider receipt is obtained (`plans/closure/advisor-consultation/receipts/20261129-live-receipt.md`)

Long-term references:

- `plans/000-long-term-specification.md#42-explicit-ownership`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/000-long-term-specification.md#27-security-requirements`
- `plans/000-long-term-specification.md#29-system-invariants`
- `plans/001-terminology-and-domain-model.md#7-agent-terms`
- `plans/001-terminology-and-domain-model.md#10-provider-terms`
- `plans/002-long-term-roadmap.md#phase-2--eggpool-and-daemon-owned-provider-connections`

Related ADRs:

- `plans/adrs/ADR-0067-advisor-consultation-is-a-bounded-second-model-read.md` (accepted 2026-11-28 — decided Option A, and settled `focus` as a required argument)
- ADR-0054 (accepted) — the input is the provider-visible sequence that record assigns to the daemon.
- ADR-0049, ADR-0050 (accepted) — the advisor's effort is an ordinary reasoning selection.
- ADR-0052 (accepted) — governs M002's command surface.

External reference (product behaviour only, not a CodeGG requirement): the mcode Advisor
beta, `https://code.minimax.io/docs/code/agents/advisor`.

## 1. Purpose and ownership boundary

The operator's recurring failure on long tasks is not a wrong edit; it is a task that
looks finished while one requested item was never met. The advisor is a second model the
main model can consult — before acting, when stuck, before changing approach, and when it
believes the task is done — so that the requirements are re-read from the operator's own
words and the remaining risks are named with a check the main model can run now.

Ownership:

- **The agent loop owns the call.** The consultation is a helper call inside the turn, like
  the approval reviewer and the title runtime — not a session turn, not a job, not a
  subagent, not a durable run.
- **The provider layer owns the wire.** The advisor request is an ordinary
  `ChatRequest` through an ordinary `Provider`; no new encoder, no new event stream.
- **The daemon owns selection.** The model is configuration and, later, a session
  selection; a frontend never invents a model id.
- **No subsystem owns a second history.** The forwarded sequence is read from the turn's
  own provider-visible messages and is not written anywhere.

## 2. Work classification

### Invariants

- The advisor has no tool palette, no permission registration, no scheduler submission, no
  subagent/plugin construction, no writer permit, and no approval-mode or sandbox effect.
- Only the bounded advice enters the conversation; the forwarded messages and raw response
  are never persisted, logged, or re-added.
- The advisor is unavailable to delegated/child loops and to its own call.
- An unresolved `provider/model` refuses rather than falling back to the turn's provider.
- Deadline, output cap and one-in-flight are configuration-owned and cannot be widened by
  the tool call. There is **no** per-turn count: ADR-0070 removed it, and neither a config field
  nor a detector may reintroduce it.

### Capabilities

- A configured turn can ask for a requirement-level review and receives structured advice.
- The operator can turn the advisor on or off and choose its model without editing YAML,
  and can see that a consultation is running and what it returned.
- The operator is told that the full conversation is sent to the advisor provider.

### Infrastructure

- `src/advisor/` (consultation service: prompt, projection, request, bounded stream) and
  its config block. It is not a capability until M001's tool surface exists and is proved.

### Polish

- Elapsed/limit affordances on the consultation row, expandable advice, docs, and the
  configuration catalogue entry.

## 3. Non-goals

- **No second agent loop, scheduler job, subagent, plugin, or durable run.** A consultation
  has no durable outcome and no resumable state.
- **No persistent advisor history.** "Earlier advice" is read from the advice already in
  the conversation.
- **No tool access for the advisor** — not even read-only investigation. The reviewer's
  `REVIEWER_ALLOWED_TOOLS` palette is deliberately not reused.
- **No automatic consultation.** The main model decides when; nothing consults on a fixed
  schedule or on every turn.
- **No change to permission, approval, sandbox, or writer semantics.** Advice is not an
  authorization.
- **No new protocol event and no storage migration.** M001 and M002 use the existing tool
  row and the existing command catalog.
- **No model catalog.** The model is configuration, never a compiled-in list.
- **No multi-advisor fan-out, debate, or voting.**
- **No change to `src/tool_advisor/`**, CodeGG's deterministic tool-selection scoring.
- **No per-session advisor selection in M001**; whether it is additive is M002's decision
  after reading the existing session-selection surface.

## 4. Current state at the planning baseline

Baseline: `77f32ebed` on `feat/auto-20261126-cae46b00`.

- The loop holds the live provider-visible request: `request.messages` is assembled,
  compacted and appended in `src/agent/loop.rs` and `src/agent/context_runtime.rs`, and
  `ToolBatchExecutor::new(self)` is constructed inside that scope
  (`src/agent/loop.rs:2166`) — but the executor receives only the loop.
- The loop already holds what the call needs: `services.provider` and
  `services.provider_registry` (`src/agent/coordinator.rs:44`, `:76`),
  `original_user_prompt` (`src/agent/loop.rs:311`), `cancel_rx`, `tool_cancellation`,
  and the token deltas that feed goal accounting (`unaccounted_input_tokens`,
  `unaccounted_output_tokens`, `total_tokens`).
- The bounded second-model shape exists twice: `ProviderReviewerBackend` with a deadline,
  output cap, scripted test backend and no-silent-provider-switch resolution
  (`src/permission/reviewer.rs`), wired at `src/agent/tool_batch.rs:1441`; and the
  one-shot `generate_title_via_provider` (`src/agent/title.rs:198`).
- Config has an additive, clamped precedent: `ApprovalReviewerConfig`
  (`crates/codegg-config/src/schema.rs:1874`). Independent effort and token budget are
  already per-request (`ChatRequest.reasoning_effort` / `thinking_budget`,
  `crates/codegg-providers/src/provider_core.rs:294`).
- Tools are typed and categorized (`src/tool/mod.rs:136`, `:160`); definitions are built
  once for every loop by `build_tool_definitions`
  (`src/agent/request_preparation.rs:920`, called from `src/agent/loop.rs:1459`), which is
  also the recursion hazard this line must gate.
- The TUI renders any tool through `CoreEvent::ToolStarted`/`ToolCompleted`
  (`crates/codegg-protocol/src/core.rs:4859`; `crates/codegg-tui/src/app/mod.rs:9585`,
  `components/messages.rs:1079`), so the consultation row needs no new event.
- Naming: `src/tool_advisor/` is deterministic tool-selection scoring
  (`src/tool/search` consumes it at `src/tool/tool_search.rs:17`), and its config key is
  `[tool_advisor]`. The new feature's `[advisor]` block is distinct and the tool name
  `advisor` is unused.

Known gaps this line closes: no way for the main model to obtain a requirement-level
review; no config surface for a second model selected independently of the turn's; no
operator affordance for it.

## 5. Target architecture

```text
operator turn
  -> agent loop holds ChatRequest.messages (provider-visible, ADR-0054)
  -> model emits tool call: advisor { focus? }
  -> tool batch intercepts by name (no generic dispatch, no permission prompt)
  -> src/advisor: project(system + first user + newest, marker)  [bounded by advisor window]
                 build ChatRequest (no tools, advisor model/effort/context window)
                 stream -> bounded text (default 6000 chars, cutoff note)
  -> tool result = advice text (the only thing added to the conversation)
  -> main model continues; usage charged to the turn and to goal accounting
```

Failure at any step returns a statement of that failure as the tool result; the turn
continues on the main model's judgement.

## 6. Dependency graph

- **Hard dependencies:** none. All interface owners are closed lines.
- **Interface dependencies (stable, read-only at the baseline):**
  - provider trait and registry (`crates/codegg-providers`) — `stream(ChatRequest)`,
    `ProviderRegistry::get`;
  - provider-visible message sequence and `ChatRequest` reasoning fields;
  - tool trait, category and definition builder;
  - config schema and catalog;
  - tool-start/completed events and the TUI tool row;
  - the daemon-owned command catalog (M002 only).
- **Soft:** the request ledger, if it can accept a non-turn request without a schema
  change. Absent that, loop counters are the accounting minimum.
- **Operational:** an advisor provider must be configured for a live receipt; the scripted
  backend covers everything else.

## 7. Milestones

### M001 — The consultation and the tool

- Class: **capability**, with an **invariant** core (no authority, bounded, attributed).
- Objective: a configured turn can call `advisor` and receive bounded structured advice
  from a second model over the provider-visible conversation, with no tool palette, no
  authority, no durable record, and no silent provider switch.
- Dependencies: none. ADR-0067 was accepted on 2026-11-28.
- Deliverable boundary: config block, `src/advisor/`, the tool definition and its gating,
  the interception seam in the tool batch, usage accounting, cancellation, the isolation
  guard and its tests.
- Exit: the acceptance criteria in `plans/implementation/advisor-consultation/001-...md`
  §13, including a guard that fails on an injected authority violation.

### M002 — The operator surface and selection

- Class: **capability** plus **polish**.
- Objective: the operator can see and choose the advisor without editing YAML, is told what
  is forwarded, and sees a truthful consultation row; the docs and the command guard agree.
- Dependencies: M001 closed.
- Deliverable boundary: `/advisor` in the daemon-owned catalog and the TUI, the
  consultation row's model/elapsed/limit affordances and expandable advice, the forwarding
  notice, the session-selection decision (additive or stop), docs, live receipt.
- Exit: `plans/implementation/advisor-consultation/002-...md` §13.

### M003 — Guidance-gated consultation

- Class: **capability**, with an **invariant** core (the bound that remains is the turn's own).
- Objective: the `advisor` call is the zero-argument call this line was ported from. The
  conversation is its input, its own description carries the call-site conditions, and no
  per-turn count exists — a provider failure spends nothing because nothing is counted.
- Dependencies: M001 and M002 closed (the live receipt followed on 2026-11-29); ADR-0070 accepted 2026-11-29, superseding
  ADR-0067 clauses 1 and 6 and restoring its clause 2.
- Deliverable boundary: the count's five layers and five documents; the `focus` argument's six
  sites and the TUI row that rendered it as a target; the description contract; the
  progress-recovery rule that made a third consultation read as a repeat; the projection's
  budget when the advisor model reports a window; the guard and the docs.
- Exit: `plans/implementation/advisor-consultation/003-guidance-gated-consultation.md` §13,
  including a guard that fails on an injected required argument, counter or configuration key.

## 8. Cross-cutting requirements

- **Security:** no authority (guard-enforced); injection hierarchy in the prompt; forwarding
  disclosure; refusal on unresolved provider; no content logging.
- **Concurrency:** one consultation in flight per turn; the tool batch continues to execute
  other tool calls normally; a cancelled consultation cannot leave a pending receiver.
- **Observability:** the consultation is attributable (turn id, advisor model, usage) in
  the loop's accounting; no message content is logged.
- **Compatibility:** additive config; absent means off and byte-identical prompts; no
  protocol or storage change.
- **Docs and guards:** `architecture/agent.md` (M001), `docs/tui.md` and
  `architecture/tui.md` (M002), `scripts/check_advisor_consultation.py` in
  `verify.sh quick`, and the existing command-catalog ownership guard for `/advisor`.
- **Comment budget:** new Rust comments count; bank through
  `python3 scripts/check_comment_budget.py --bank` rather than deleting rationale.

## 9. Verification strategy

1. Focused unit matrix with a scripted provider (success, timeout, provider error, empty,
   malformed, truncated, over-window projection, unresolved provider, no tools).
2. Static guard with `--self-test`, wired into `quick`.
3. `scripts/verify.sh quick` on the delivered tree.
4. The unfiltered `cargo test -p codegg-tui --test tui_render` family when the tool surface
   or the row changes (the recorded eight failures are pre-existing and out of scope).
5. A live receipt on a built binary: the operator status read, a consultation served with its
   row, and the disclosure in both states. **Obtained 2026-11-29**
   (`plans/closure/advisor-consultation/receipts/20261129-live-receipt.md`): `/advisor` resolved
   live, three consultations at 3.7 / 4.3 / 5.1 s, and the served text hidden then shown. The
   unavailable and cancelled arms stay scripted — they are refusal paths, and spending provider
   inference to provoke a refusal adds nothing. **M003 is exempt** from any receipt: its evidence
   is the scripted matrix.

## 10. Risks and decision points

- **Compacted view.** The advisor sees the provider-visible sequence, which compaction may
  have shortened. Mitigation: pin `original_user_prompt` and mark omissions. Reading the
  durable store instead is rejected in ADR-0067 (second authority).
- **Cross-provider construction.** `ProviderRegistry::get` returns `&dyn Provider`; the
  advisor needs an owned instance. If `clone_box` cannot be obtained for a registry entry,
  M001 stops and reports rather than falling back to the turn's provider.
- **Progress-recovery keying, resolved by ADR-0070.** An argument-less tool called twice
  shares one `action_key()`, and the ladder credits only the **first** changed result for a key
  (`same_action_count == 1`), so consultations from the third on read as `ExactRepeat` and draw
  a recovery instruction. ADR-0070's amendment of 2026-11-29 records this; M003 W4 makes changed
  advice progress, either by keying the observation on the conversation actually forwarded — its
  real argument — or by crediting an argument-free read-effect call whose result changed.
  Neither may weaken the anti-volatility bound for argument-bearing read surfaces, and no nonce
  or counter may manufacture distinctness.
- **Command catalog counts.** The `command_catalog_m007d` recorded counts are stale at the
  baseline (159 shipped / 40 frontend forms vs 161 / 42 recorded). `/advisor` must not
  deepen the gap; M002 either reconciles the counts in the same change or stops and reports
  that the reconciliation is owned elsewhere.
- **Provider guard ownership.** The call must use the same provider path the reviewer does;
  `check_provider_resilience_ownership` and `check_provider_qualification` must stay green.
- **Advice artifacts on the advisor provider (observed 2026-11-29).** The live run returned two
  self-referential refusals — the forwarded conversation's last message was the instruction to
  consult, so the second model answered that instruction — and one provider tool-call echo in
  `<|DSML| …>` markup served verbatim as advice. The echo is the artifact class M003 §8 records as
  a separate, untouched finding: classifying a provider tool-call echo as a malformed response is
  **not implemented**, and the receipt reproduces it on demand. This is the line's next candidate
  and it is not claimed fixed.
- **Surface creep.** Anything that adds a second history, a scheduler job, or a tool
  palette is out of scope and returns to this roadmap.

## 11. Completion definition

M001, M002 and M003 are **closed**, each with a closure record, the isolation guard in `quick`,
a live receipt showing a real consultation and its row (obtained 2026-11-29 for M001 and M002),
and no unresolved high or medium finding. M003's evidence is the scripted matrix plus the
request-message integration assertion. §10's advice-artifact bullet is a named follow-on and does
not hold any milestone open: it is a defect of the reply's classification, not of the call, the
row or the disclosure these milestones deliver. Absent config leaves the product
indistinguishable from the baseline.

## 12. Milestone status table

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| M001 the consultation and the tool | **closed** — implementation, `verify.sh quick` green, and the live-provider receipt obtained | `plans/implementation/advisor-consultation/001-bounded-second-model-consultation.md` | `plans/closure/advisor-consultation/001-status.md` | none — ADR-0067 accepted 2026-11-28 |
| M002 the operator surface and selection | **closed** — implementation, `verify.sh quick` green, session-scoped selection cancelled on evidence, and the live-provider receipt obtained | `plans/implementation/advisor-consultation/002-operator-surface-and-selection.md` | `plans/closure/advisor-consultation/002-status.md` | M001 closed |
| M003 guidance-gated consultation | **closed** — parameterless call, no per-turn count, guidance-gated description, `verify.sh quick` green, and the request-message integration assertion obtained | `plans/implementation/advisor-consultation/003-guidance-gated-consultation.md` | `plans/closure/advisor-consultation/003-status.md` | none — ADR-0070 accepted 2026-11-29 |
