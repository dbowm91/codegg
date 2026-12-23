# Provider Reasoning Metadata Truthfulness Milestone R001 — The declaration is the offer

Status: implemented — closed; closure record `plans/closure/provider-reasoning-metadata-truthfulness-corrective/001-status.md`.

Repository baseline: `1c40b84cb` (branch `feat-auto-20261128-eff72923`).

Source roadmap:

- `plans/subsystems/provider-reasoning-metadata-truthfulness-corrective-addendum.md#7-milestones` (R001)

Long-term requirements:

- `plans/000-long-term-specification.md`
- `plans/001-terminology-and-domain-model.md`

Applicable ADRs:

- ADR-0050 — per-model reasoning capability authority. Preserved; this milestone answers the question ADR-0050 left to policy.
- ADR-0080 — sibling line; no dependency.

Primary class: invariant

## 1. Objective

A model's record alone determines what effort levels are offered and what may reach a provider. A model whose record declares no effort axis offers no effort options. A stored selection the model no longer declares degrades with a notice, never a provider-side 400.

## 2. Why this milestone is ready

Decision D1 was answered by the owner on 2026-12-04: offer nothing outside the record. The offer path, the asset records and the encode seam were read at `1c40b84cb`.

## 3. Current implementation evidence

**The offer.** `crates/codegg-protocol/src/provider.rs::reasoning_options` has three arms that set `fallback = true` and return `crate::core::KNOWN_REASONING_EFFORT_LABELS`: an absent payload, and the two "not established" axis states. `ReasoningOptionSet.fallback`'s doc says a frontend that shows a fallback must say so, because the ladder is "a convenience vocabulary, not a statement about the model". The test beside the function asserts that the fallback offers every known label.

**The records.** `crates/codegg-core/assets/model-adapters/opencode_go.toml` dates its source (the gateway catalog, read 2026-11-24) and states the rule this milestone implements: a model that publishes no effort list publishes no effort control, so the dimension is `unsupported` rather than a fallback ladder it would refuse. `opencode_go_deepseek.toml` declares exact records for `deepseek-v4.1-flash` (`low`, `high`, `max`) and `deepseek-v4-pro` (`high`, `max`), then a family match `(?i)deepseek` that declares nothing.

**The wire.** `crates/codegg-providers/src/capability.rs::apply_reasoning_capability_policy` is a thin wrapper over the kernel's `reasoning_capability_notices_neutral`; the kernel's neutral capability type is status-only and never validates a label. `wire_intent` carries an `Effort(label)` verbatim. So the accepted set is CodeGG's business, and nothing today refuses a label the record does not declare.

**The unverified premise.** The shipped dispositions (`unknown → Allow`, `unsupported → WarnDrop`, `mixed → WarnDrop`) are quoted from `plans/closure/provider-reasoning-admission-corrective/001-status.md`, not re-read in the planning pass. Work package A reads the constructed policy before any code change.

## 4. Invariants that must not regress

- No label is **offered** unless the model's record declares it. The known-label ladder is never an offer.
- No label **reaches a request** unless the record declares it. The one exception is a stored selection the record no longer declares: dropped before encoding, with a notice, never rewritten.
- A provider that publishes nothing stays usable: the turn proceeds on the model's own default, and nothing refuses.
- The model's own labels and their order are preserved.
- No guard weakened, no test `#[ignore]`d, no `#[allow]`/`#[expect]` added. The fallback test is rewritten, with old and new quoted.

## 5. Scope

### In scope

- `crates/codegg-protocol/src/provider.rs::reasoning_options` and the `fallback` field's meaning.
- The encode path in `crates/codegg-providers/src/capability.rs` where an undeclared label would pass.
- The selector that consumes `fallback`.
- The records where a declaration is missing.
- The test that pins the ladder.

### Explicitly out of scope

- The kernel's `adaptation` decision function.
- The wire encoders' field mapping.
- Provider credential resolution and catalog discovery.
- The model picker's layout, filtering or persistence.

## 6. Required production changes

### Offer

- `reasoning_options` returns the record's `accepted_effort_labels` in the record's order when the axis is `Supported`. When the payload is absent or the axis is not established, it returns an empty effort set.
- `fallback` is kept for wire compatibility and stops being a ladder carrier. Its doc is rewritten to say that an empty set with `fallback = true` means "nothing is published", not "here is a vocabulary".
- A selector that shows a fallback today is changed to show no effort options and, where the surface has room, the reason.

### Encode

- Before `wire_intent` builds an `Effort(label)`, the label is checked against the record's accepted set. An undeclared label is dropped with `NOTICE_REASONING_DROPPED` (or the existing uncertain notice), never sent.
- This is the half that survives version skew: an older frontend that owns its own known-label list cannot put an undeclared label on the wire.

### Records

- The exact record for the configured model lands **before** the ladder is removed, so the decision is not delivered to the owner as a lost control.
- A model that remains on a declares-nothing family match offers nothing until an exact record exists.

### Documentation and static guards

- `architecture/provider.md` and `architecture/model-adapters.md` state the provenance rule.
- `docs/providers.md` tells a user what an empty effort selector means.

## 7. Ordered work packages

### Work package A — Read the constructed policy

Intent: the dispositions are facts, not quotes.

Required changes: none. Read the constructed `ReasoningCapabilityPolicy` and the axis states; record each disposition in code in the closure record.

Acceptance evidence: the construction site and the dispositions, named.

### Work package B — Settle the configured model

Intent: know which record the owner's model resolves to.

Required changes: none. Compare the configured model id against the daemon's catalog and the adapter's exact and family matches. The open question is `deepseek-v4-flash` versus `deepseek-v4.1-flash`; the second has an exact record and the first would fall to the declares-nothing family match.

Acceptance evidence: the resolved record named in the closure record.

### Work package C — The offer

Intent: the record is the offer.

Required changes: `reasoning_options` returns declared labels only; an unestablished axis returns an empty effort set; `fallback` keeps its field and loses its ladder.

Acceptance evidence: a test per axis state; a test that an unestablished model offers no label.

### Work package D — The encode refusal

Intent: an undeclared label cannot travel.

Required changes: check the label against the record's accepted set before encoding; drop with a notice.

Acceptance evidence: a test that an undeclared label is dropped and a notice is produced; a test that a declared label passes unchanged.

### Work package E — The exact record

Intent: the owner's model keeps its control.

Required changes: add the exact record for the configured model, sourced and dated, before removing the ladder.

Acceptance evidence: the selector for that model shows its published labels.

### Work package F — Rewrite the pinned test

Intent: the old expectation is replaced deliberately.

Required changes: rewrite the test that asserts the fallback offers every known label, quoting old and new in the commit message.

Acceptance evidence: no test asserts the ladder; the commit message carries both expectations.

### Work package G — The live receipt

Intent: prove the selector.

Required changes: a `tui-test` lane against the owner's configured model showing the selector's contents, for a declaring model and a declares-nothing model.

Acceptance evidence: the receipts.

## 8. Failure, cancellation, restart, and contention semantics

- A stored label the model no longer declares degrades at turn admission with a visible notice; the stored value is not overwritten.
- A turn with no explicit selection proceeds on the model's default; nothing refuses.
- A capability payload that arrives after a selection is applied re-evaluates the offer; it does not retroactively change a sent request.
- Two model rows cannot share one ladder; each row resolves its own record.

## 9. Compatibility and migration

`ReasoningCapabilityDto` and `ReasoningOptionSet` keep their shape; `fallback` keeps its meaning as a provenance marker. A peer that publishes no payload still reads as "not established". No migration: capability is a property of `(provider, model)`, not of a connection revision.

## 10. Required tests

### Focused unit tests

- `reasoning_options` for absent, unsupported and supported axes.
- A supported axis with zero declared labels offers zero labels.
- The record's order is preserved.

### Integration tests

- A turn whose stored label the model does not declare degrades with a notice.
- An undeclared label supplied to the encoder is dropped.

### Negative tests

- An undeclared label is unofferable **and** unreachable on the wire.
- A provider that publishes nothing still completes a turn.

### Migration and compatibility tests

- The rewritten fallback test, with both expectations quoted.

## 11. Required verification commands

```bash
cargo test -p codegg-protocol --locked
cargo test -p codegg-providers --locked
cargo test -p codegg-core --locked
python3 scripts/check_reasoning_intent_fidelity.py
rustfmt --edition 2021 --check <each changed file>
```

The implementer does not run `scripts/verify.sh`; the orchestrator runs `scripts/verify.sh quick` before the milestone is reported complete.

## 12. Documentation updates

- `architecture/provider.md` — the provenance rule.
- `architecture/model-adapters.md` — the record's rule and its source date.
- `docs/providers.md` — what an empty effort selector means.

## 13. Acceptance criteria

1. An unestablished model offers no effort label.
2. A declaring model offers exactly its record's labels, in order.
3. An undeclared label cannot reach the wire.
4. A stored undeclared label degrades with a notice, not a 400.
5. The configured model has an exact record before the ladder is removed.
6. The fallback test is rewritten with both expectations quoted.
7. `quick` passes.

## 14. Stop conditions

Stop and report rather than improvise when:

- the axis states cannot distinguish "not established" from "supported with zero labels";
- removing the ladder makes a provider that publishes nothing unusable;
- the encode refusal requires a kernel change;
- `fallback` cannot be kept for wire compatibility without carrying the ladder.

## 15. Closure evidence required

- The constructed policy and its dispositions.
- The configured model's resolved record.
- A live receipt for a declaring and a declares-nothing model.
- The rewritten test with old and new quoted.
- `quick` result, labelled as run or not run.

## 16. Handoff notes

- The asset's own header already states this rule. The code contradicts it; that is the defect, not a missing decision.
- Do not start by deleting `KNOWN_REASONING_EFFORT_LABELS`. Start by reading the policy and adding the exact record, or the owner's model loses its control and the change looks like the previous overcorrection.
- The encode check is not optional. Without it, a stale frontend can still send the label the offer no longer shows.
