# The screenshot-description condition can be discharged (E012)

Status: **closed**. Implemented 2026-12-08 as the restatement branch: the inventory found no model advertising `supports_vision`, so the condition is restated in capability terms and the absence recorded; closing quick gate green on `39cbe3708`. See `plans/closure/closure-evidence-completion-corrective/012-status.md`.
Repository baseline: `ab490ee0d` on `feat/auto-20261128-eff72923`.

Source record: `plans/closure/closure-evidence-completion-corrective/005-status.md`
(E005) is conditionally closed. Criterion 10's transcript-artifact clause is
met; the screenshot-to-model description and the model-driven iteration are the
one condition, stated as "no provider credential was available". A live
provider credential now exists, so the stated reason is obsolete even though
the condition may still be real for a different reason: the description also
needs a model whose media capability is established.

Prior passes: E005, E006 and E010
(`plans/implementation/closure-evidence-completion-corrective/005-browser-local-acceptance.md`,
`.../006-review-loop-artifact-truth.md`,
`.../010-browser-measurement-completion.md`).
E010 records that "The credential-bound screenshot-to-model description stays
unclaimed; this record does not move it."

Applicable contracts: `architecture/tool.md` (the browser tools and the
review actions), `architecture/config.md` (the `[browser]` section),
`architecture/projection.md`, and the media contract in
`architecture/provider.md` (`MediaCapabilities` and
`ModelInfo::image_discovery`) under ADR-0082;
`crates/codegg-providers/src/provider_core.rs::ModelInfo::supports_vision`;
`provider_connection_models.supports_vision`
(`crates/codegg-core/src/session/schema.rs`);
`src/browser/review.rs::ViewportReport::screenshot_attachment` and
`screenshot_withheld`.

## 0. What this pass covers

| Origin | Claim | State on this tree |
|---|---|---|
| E005 record | criterion 10's model description is credential-bound | a live provider credential is available in the environment; the remaining requirement is a configured, credentialed model whose `supports_vision` is true |
| the agent-media P005 and P006 registry rows | the same single condition | the rows still say "credential-bound" |

## 1. Adjudication

The condition was written when no provider credential was available. That
reason is now false. The condition itself is not automatically false: the
description needs an image-capable model, and ADR-0082 records that
`ModelInfo.supports_vision` is one boolean that conflates capable,
incapable and unknown, with discovery setting `false` for "unknown" in
at least one provider. The pass must therefore inventory the configured models
before it claims either outcome.

The review loop already produces an attachment and a withholding reason
(`screenshot_attachment`, `screenshot_withheld`); what is missing
is a model that can read the attachment and a recorded description.

## 2. Objective

Either a live receipt records a vision-capable model's description of the
review screenshot, or the condition is restated in the exact terms the tree
can test — a configured, credentialed model whose `supports_vision` is
true — and the absence of such a model is recorded. There is no third state.

## 3. Invariants that must not regress

- Never set `supports_vision` to true for a model that has not
  advertised it. The flag is evidence, not a switch.
- A `false` that means "unknown" is not evidence of incapability.
- The browser's egress, approval and withholding contracts are unchanged.
- No screenshot or file content is committed; the receipt names the attachment
  and the description, not the bytes.
- The agent-media P005 and P006 stay conditionally closed until the condition
  is actually discharged.

## 4. Scope

### In scope

- The configured-model capability inventory.
- One live description lane if a capable model exists.
- The dated restatement if none exists.
- E005's record and the P005/P006 registry rows.

### Explicitly out of scope

- Changing a provider's discovery result or the media capability model.
- Adding a new provider or a new model.
- Making the screenshot description a product requirement for every model.
- Reopening the browser gates E005 and E006 already evidenced.

## 5. Work packages

### WP-A — inventory the configured models

List every configured connection's models and their `supports_vision`
values from `provider_connection_models`
(`crates/codegg-core/src/session/schema.rs`; written by
`crates/codegg-core/src/provider_connections.rs`) and from `ModelInfo` in
`crates/codegg-providers/src/provider_core.rs`. State which of the three
states each value represents, using the provider's discovery comment. Do not
flip a value.

Acceptance evidence: a table of connection, model, value and meaning, with the
query or command that produced it.

### WP-B — the live description, if a capable model exists

Run the isolated lane (isolated HOME and daemon home under `/private/tmp`):
the review audit produces the screenshot attachment;
the capable model receives it and returns a description; record the request's
model, the attachment identity and the description. The prompt must not
contain the description it asks for.

Acceptance evidence: the receipt and the frame; E005 criterion 10's second
clause marked met; P005/P006's condition removed with a dated block.

### WP-C — the restatement, if none exists

Replace the obsolete reason in E005's record and the two registry rows with
the exact condition: "a configured, credentialed model whose
`ModelInfo.supports_vision` is true". Record the inventory result — either no
configured model advertises the capability, or every `false` is the unknown
state of WP-D. Keep the milestone conditionally closed.

Acceptance evidence: dated blocks quoting the old credential-bound sentence
and the new one; the inventory attached; no status word changed to closed.

### WP-D — the unknown-value case

If every configured model is `false` because discovery does not
advertise the capability, record that as ADR-0082's unknown state and name the
missing publication, not "the models are incapable". The condition remains
open with that named blocker.

Acceptance evidence: the provider's discovery comment and the exact models it
covers.

## 6. Failure, restart and contention semantics

Not applicable to production. The lane's failures are recorded: no credential,
no capable model, a provider refusal, an unreadable attachment, or a
description that cannot be attributed to the model. Each is a named outcome,
not a pass.

## 7. Compatibility and migration

No production change is required for WP-C or WP-D. WP-B is evidence only. If a
capability inventory needs a test-only seam, it stays behind the existing test
gate and adds no production setter.

## 8. Required tests

No production test is required for the restatement. WP-B's evidence is the
live receipt. If the inventory gains a helper, it is a test-only or script
check with a focused assertion, and it does not assert a model's capability
that the provider did not publish.

## 9. Required verification

```bash
git diff --check
python3 scripts/check_doc_budget.py
scripts/verify.sh quick
```

If WP-B changes no code, `scripts/verify.sh full` is not required. If a
test-only seam changes, run the focused family and the full gate.

## 10. Documentation updates

E005's record, the P005 and P006 registry rows, and the closure-evidence
addendum's E005 row. If the media capability's three-state meaning needs a
sharper sentence, amend `architecture/provider.md` with a dated note rather
than rewriting ADR-0082.

## 11. Acceptance criteria

- The inventory names every configured model's `supports_vision` value
  and its meaning.
- Either a live receipt records the description, or the condition is restated
  in terms of `supports_vision` and the absence is recorded.
- No capability flag is changed.
- P005 and P006 are closed only if the description was actually obtained.
- `scripts/verify.sh quick` is green.

## 12. Stop conditions

The agent must stop and report rather than improvise when:

- the configured-connection inventory cannot be produced from the tree;
- the provider refuses the image or the attachment cannot be read;
- the description cannot be attributed to the model;
- discharging the condition would require changing a capability flag or
  adding a provider.

## 13. Closure evidence required

- Dated blocks in E005's record and the two registry rows.
- The capability inventory with its source.
- The live receipt and frame if WP-B ran.
- The addendum's E005 row updated to match.

## 14. Handoff notes

- "No credential" is no longer the reason. Do not repeat it.
- A `false` capability is not a negative result until the provider's
  discovery comment says it is. ADR-0082 is the authority on that distinction.
- The E010 receipt's two-run transcript is still the evidence for criterion
  10's first clause; this pass owns only the second.
