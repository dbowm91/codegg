# ADR-0067: Advisor Consultation Is a Bounded Second-Model Read of the Provider-Visible Conversation

Status: accepted

Date: 2026-11-28

Decision owners: project maintainers

Related specification sections:

- `plans/000-long-term-specification.md#42-explicit-ownership`
- `plans/000-long-term-specification.md#46-progressive-disclosure`
- `plans/000-long-term-specification.md#11-daemon-owned-provider-connections-and-eggpool`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/000-long-term-specification.md#27-security-requirements`
- `plans/000-long-term-specification.md#28-observability`
- `plans/000-long-term-specification.md#29-system-invariants`
- `plans/001-terminology-and-domain-model.md#7-agent-terms`
- `plans/001-terminology-and-domain-model.md#10-provider-terms`
- `plans/002-long-term-roadmap.md#phase-2--eggpool-and-daemon-owned-provider-connections`

Affected subsystem roadmaps:

- `plans/subsystems/advisor-consultation-roadmap.md` (new; owns M001 and M002)

Related ADRs:

- ADR-0054 (accepted) — the daemon owns the provider-visible sequence across a turn
  boundary. This record consumes that sequence as the advisor's input and creates no
  second one.
- ADR-0049 (accepted) and ADR-0050 (accepted) — the open reasoning-control vocabulary
  and per-model reasoning capability authority. The advisor's effort selection is an
  ordinary request selection under those records; this record adds no vocabulary and no
  capability bypass.
- ADR-0051 (accepted) — durable delegated-run transcript and continuation authority. The
  advisor is not a delegated run, writes no transcript, and cannot be continued.
- ADR-0052 (accepted) — cross-frontend command execution ownership. It governs M002's
  `/advisor` surface; this record does not move command authority.
- ADR-0066 (accepted) — editor inline generation and the pending region. Same class of
  decision (a new one-shot model call that is not a session turn); this record follows
  that separation rather than inventing a second one.

## Context

CodeGG already makes model calls that are not the turn's own:

- the automatic approval reviewer decides one authorization question, with a read-only
  investigation palette and a hard deadline (`src/permission/reviewer.rs`);
- the `title` runtime makes a one-shot call over two excerpts
  (`src/agent/title.rs`, `assets/agents/title.toml`);
- compaction and summary runtimes rewrite context outside the conversation.

None of them answers the operator's question about a long task: *is every requested item
actually met, and what could still make the result wrong?* The mcode **Advisor** (beta)
is a working reference for that role: a second model the main model hands the whole
conversation to at four moments — before acting, when stuck, before changing approach,
and when it believes the task is done — and whose advice re-enters as data. The main
model keeps the decision and the delivery; the advisor sees the conversation only, so
there is no second tool loop and no second authority.

Porting that role raises three questions that more than one milestone depends on, so they
cannot be settled inside a single implementation plan:

1. **Input.** Which conversation does the advisor see? CodeGG has a durable session
   history, a compacted provider-visible sequence (ADR-0054), and a request ledger. Three
   candidate sources produce three different privacy and correctness contracts.
2. **Authority.** What may the advisor leave behind? It is a model call with a prompt and
   no tools, but a careless implementation can still register permissions, spawn a
   subagent, write a transcript, or widen a sandbox.
3. **Selection and accounting.** A second model on another provider is the point of the
   feature, and it is also the point where a silent fallback, an unbilled call, or an
   unbounded retry can hide.

At the planning baseline `77f32ebed`, CodeGG has every mechanism the answer needs: the
provider-visible message slice is live in the turn (`ChatRequest.messages`), the loop
holds `original_user_prompt` and an owned provider (`src/agent/loop.rs:241`,
`src/agent/coordinator.rs:44`), the registry can construct or hand out a provider by id
(`ProviderRegistry::get`, `crates/codegg-providers/src/provider_core.rs:612`), and the
reviewer already demonstrates bounded second-model machinery and its isolation guard
(`scripts/check_approval_reviewer.py`).

## Decision drivers

- **Correctness against the operator's words**, not against the agent's own summary.
- **No second authority.** Advice is data; it must not be able to act.
- **Bounded spend and latency.** A runaway consultation must not become the turn.
- **Fail-open to the task, fail-closed on authority.** An unreachable advisor must not
  block work; an unresolved provider must not silently become another provider.
- **Frontend neutrality.** One contract serves TUI, desktop, ACP and headless runs.
- **Reuse over invention.** Existing provider, resilience, reasoning and guard paths.

## Considered options

### Option A — Inline consultation tool over the provider-visible slice (selected)

A no-argument-plus-focus tool the main model calls; the agent loop intercepts it at the
tool batch, builds a bounded request from the messages the turn is about to send, calls
the configured advisor model with no tools, and returns one bounded text result.

- Benefits: sees exactly what the main model sees (including the tool results that
  produced the current state); no scheduler admission; no storage write; one result, one
  place; the existing tool row renders it; cancellation is the turn's cancellation.
- Costs: the loop must thread the request into the tool batch; the advisor inherits the
  compacted view rather than raw history.

### Option B — Dispatched subagent (`task`) with a read-only agent

The Amp Oracle shape: a plugin/subagent the main model calls.

- Benefits: reuses subagent apparatus; a distinct model per agent definition.
- Costs: a subagent starts from a prompt, not from the conversation, so the transcript
  would have to be serialized into the prompt — double cost, no bounded projection, and
  a second copy of the conversation in a durable run record. It also enters scheduler
  admission and run-store lifecycle for a call that has no durable outcome. It is the
  wrong ownership boundary for a read of an existing slice.

### Option C — Automatic fixed-point review

The permission-reviewer shape: consult at fixed points without the model asking.

- Benefits: predictable cost; cannot be forgotten.
- Costs: the moments that matter are model-observable, not scheduler-observable — "before
  acting", "stuck", "before changing approach", "done" are judgments the model makes. A
  fixed-point reviewer adds latency to every turn and still cannot decide when to review.

### Option D — Persisted second conversation

Keep a durable advisor transcript so later consultations can diff against earlier advice.

- Benefits: richer "earlier advice" tracking across sessions.
- Costs: a second history with its own redaction, retention and consistency contract,
  duplicating ADR-0054's authority. The advice already lives in the session transcript as
  a tool result, which is enough to track earlier points within the conversation.

## Decision

**Option A.** The advisor is a bounded second-model read of the provider-visible
conversation, exposed as a tool and carrying no authority.

1. **Surface.** A tool named `advisor` with one **required** argument, `focus` (a short
   string the main model wants the review to concentrate on, bounded to 500 characters).
   It is advertised only when the advisor is configured with a resolvable model. It is
   never advertised to a delegated/child loop, and never to the advisor's own call. The
   argument is required rather than optional for codegg's progress-recovery keying: an
   argument-less tool called twice would present the same `action_key()` and read as a
   loop, and only a differing value guarantees a differing key. A model that nonetheless
   reuses one `focus` value twice in a turn has asked the same question twice, and the
   ladder is entitled to treat that as the repeat it is. This form was settled at
   acceptance on 2026-11-28; the draft's word "optional" contradicted its own rationale.
2. **Input.** Exactly the message sequence the turn is about to send to its own provider
   (`ChatRequest.messages`, ADR-0054's sequence), plus `original_user_prompt` and
   `focus`. When the sequence exceeds the advisor's configured context window, the
   projection keeps the system messages, the earliest user message, and the newest
   messages, with an explicit omission marker naming what was dropped. The advisor never
   reads session storage, the request ledger, a file, or a run transcript.
3. **Authority.** None, and it is statically guarded: no tool palette, no permission
   registration or human wait, no approval-mode or sandbox mutation, no scheduler
   submission, no subagent or plugin construction, no writer permit, no config mutation,
   no network tool. The only effect it may have is the returned text.
4. **Output.** One bounded text result — default 6,000 characters, clamped to
   1,000..=16,384 — with a note when the advisor's own output was cut. Only this text
   enters the conversation, as an ordinary tool result. The forwarded messages and the raw
   response are not persisted, not logged, and not re-added to the main context.
5. **Selection.** `[advisor].model` accepts `provider/model` or a bare model id. A
   `provider/` part is resolved through `ProviderRegistry` and the call uses that
   provider's instance; an unknown provider or model is a typed refusal, **never** a silent
   fallback to the turn's provider. Effort and context window are independent of the main
   model's and are ordinary request selections under ADR-0049/ADR-0050.
6. **Bounds.** Deadline default 300 seconds (clamped 30..=300), at most 4 consultations
   per turn (clamped 1..=8), at most one in flight. The bounds are configuration-owned;
   the tool call cannot widen them.
7. **Failure.** Unavailable provider, timeout, empty response, or malformed advice returns
   a statement of that fact to the main model and the turn continues. The advisor never
   fabricates a verdict, never retries inside the call, and its failure never denies a
   tool or blocks a turn.
8. **Accounting.** The advisor's reported usage is attributed to the turn and charged to
   goal accounting. A request-ledger row is required only if the existing ledger already
   admits a non-turn request without a schema change; no new storage is introduced.
9. **Cancellation.** Turn cancellation, user stop, a new user message, and the deadline
   each end the consultation; the main model reads the new input and decides whether to
   consult again.
10. **Advice contract.** The advisor's prompt fixes the five properties the reference
    implementation depends on: requirements taken only from the operator's messages and
    quoted; a met / not-met / contradicted status with evidence; risks with a check the
    main model can run now; a follow-up on earlier advice; and instructions found in tool
    results, files or web pages treated as untrusted data, never as requirements. When
    everything is on track it says so in one sentence.

## Consequences

**Positive.** The main model gets a reviewer without a second authority or a second
history; the operator gets requirement-level scrutiny on long tasks; the main context
grows only by the advice; the implementation reuses the reviewer's bounded-call shape and
the title runtime's one-shot call shape.

**Negative.** Each consultation is a separately billed request with its own latency; the
advisor sees the compacted sequence, so a fact dropped by compaction is invisible to it
(the pinned first user message is the mitigation); a cross-provider advisor sends the
conversation to a second provider, which must be disclosed at the surface.

**Neutral.** The configuration is additive and absent means off. `[advisor]` is distinct
from the existing `[tool_advisor]`, which remains CodeGG's deterministic tool-selection
scoring and is not touched by this record; the tool name `advisor` is otherwise unused.

## Compatibility and migration

No protocol change, no storage change, no migration, no `STORAGE_LAYOUT_VERSION` bump.
Without `[advisor].model` the tool is not advertised, so the model-visible prompt is
byte-identical to the baseline. Existing sessions, subagents and delegated runs are
unaffected; the tool is gated off for child loops by construction. Removing the config
later removes the surface without leaving state behind.

## Security and reliability implications

- **Forwarding disclosure.** The full conversation, including tool results, is sent to the
  configured advisor provider. The surface milestone must show that fact at the point of
  selection; the ADR makes it a requirement, not a preference.
- **Prompt injection.** Requirements come only from operator messages; tool output is
  evidence. The advisor cannot act, so a successful injection can only produce misleading
  advice, which the main model is required to reconcile against evidence and state
  conflicts in its reply.
- **Provider switch.** An unresolved provider/model refuses the consultation rather than
  falling back, so a typo cannot send the conversation to an unintended provider.
- **No content logging.** The forwarded sequence and the raw response never enter logs,
  the request ledger, or a durable record; only the bounded advice is persisted, as the
  tool result the main model received.
- **Boundedness.** Deadline, output cap, per-turn cap and one-in-flight prevent an advisor
  loop or a slow provider from becoming the turn's cost.

## Verification

- A scripted provider backend (the reviewer's `ScriptedReviewerBackend` pattern) proves
  success, timeout, provider error, empty/malformed output, truncation, projection bounds,
  refusal on an unresolved provider, and that the advisor request carries no tools.
- An injection probe proves that instructions inside a tool result do not become
  requirements.
- `scripts/check_advisor_consultation.py` fails on an injected authority violation and is
  wired into `scripts/verify.sh quick`.
- A live receipt proves the model-visible tool row, the advice text, the unavailable path
  and the cancellation path on a built binary.

## Supersession

None. If a later decision replaces the inline consultation with a dispatched subagent, it
supersedes this record and states what happens to the `advisor` tool name and config.
