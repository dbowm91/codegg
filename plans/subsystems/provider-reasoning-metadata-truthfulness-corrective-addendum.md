# Provider Reasoning Metadata Truthfulness Corrective Addendum

Status: closed — all three milestones (R001–R003) are closed; R001's live-selector condition is discharged by a captured-catalog trajectory over loopback, not by a live provider request.

Long-term references:

- `plans/000-long-term-specification.md`
- `plans/001-terminology-and-domain-model.md`
- `plans/002-long-term-roadmap.md`

Related ADRs:

- `plans/adrs/ADR-0050-per-model-reasoning-capability-authority.md` — the authority model this line preserves. It is **not** reopened; R001 answers a question ADR-0050 left to policy.
- `plans/adrs/ADR-0080-daemon-effect-command-scope-authority.md` — sibling line; no dependency.

Supersedes, in the narrow parts named here:

- The disposition recorded for offerable labels in `plans/closure/provider-reasoning-admission-corrective/001-status.md`. That corrective fixed a real outage — fail-closed admission refused every turn on providers that publish no capability record — and its fix is why an undeclared label now travels to the wire. This line keeps the outage fixed and removes the guessing.

## 1. Purpose and ownership boundary

This line owns **the provenance of every reasoning label a user can select and every label that reaches a provider request**.

The owner's finding, verbatim: "Reasoning levels are completely wrong and seem to be a blanket covering of minimal/default to high. This MUST be forbidden - we cannot guess on this. Models do not all have the same reasoning levels and model calls will FAIL if we send the wrong ones." And: "Avoid hardcoding values. We can do this dynamically from the provider, or research shipping fallbacks. but still, not to be manually hardcoaded."

It does not own the kernel's decision function (`eggpool_wire::adaptation`), the wire encoders, the model picker's non-reasoning columns, provider credential resolution, or the model catalog's discovery path. It owns CodeGG's records and the choice of policy those records imply.

## 2. Work classification

### Invariants

- No reasoning label reaches a request unless the model's own record declares it. The one exception is a **stored** selection the record no longer declares: it is dropped before encoding, with a notice, and never silently rewritten.
- No label is offered to a user unless it traces to a dated, attributable source. The known-label ladder is not a source and is never an offer: a model whose record declares no effort axis offers no effort options.
- A stored selection that a model no longer declares degrades with a visible notice, never a provider-side 400.
- The model's own accepted labels and their order are preserved; CodeGG never reorders or invents one.

### Capabilities

- The effort choices a user sees are the model's published ones.
- When nothing is published, the surface offers no effort options and says why, instead of presenting a vocabulary as fact.

### Infrastructure

- The reasoning blocks of `crates/codegg-core/assets/model-adapters/*.toml` are generated from a captured provider catalog, with a `--check` that fails on drift.
- Exact-model coverage: a renamed model cannot silently fall through to a family match that declares nothing.

### Polish

- The fallback marker, when a fallback survives the decision, is visible in the selector rather than implied by a protocol field.

## 3. Non-goals

- Replacing the kernel's capability machinery. `apply_reasoning_capability_policy` stays a thin wrapper; the facts stay CodeGG's.
- Querying provider APIs at request time to learn a ladder. The records are captured, dated and reviewed; a live probe would make a turn depend on a network read that can fail.
- Emitting a `.rs` table. The tree already compiles the TOML assets into the binary through `crates/codegg-core/build.rs`, so generation belongs at the data layer — this is the "smallest truthful mechanism" answer to the owner's suggestion, not a rejection of it.
- Re-litigating ADR-0050's per-model authority.
- The model picker's layout, filtering or persistence.

## 4. Current state

**The offer path.** `crates/codegg-protocol/src/provider.rs::reasoning_options` derives what a frontend may offer. When the capability payload is `None`, or the effort axis is not established, it offers `KNOWN_REASONING_EFFORT_LABELS` — the known-label ladder — and sets `fallback = true`. Its own doc comment is explicit: "A frontend that shows a fallback must say so: the known-label ladder is a convenience vocabulary, not a statement about the model." When the axis is `Supported`, it offers `accepted_effort_labels` in the capability's order.

So the owner's "blanket covering of minimal/default to high" is, mechanically, `KNOWN_REASONING_EFFORT_LABELS` in front of a model whose capability is not established. The claim is confirmed; what it is not is a hardcoded per-model table. The per-model records exist and are sourced.

**The records.** `crates/codegg-core/assets/model-adapters/opencode_go.toml` dates its source: the gateway's model catalog, `GET https://opencode.ai/zen/go/v1/models`, read 2026-11-24. `opencode_go_deepseek.toml` declares `deepseek-v4.1-flash` → `["low","high","max"]` and `deepseek-v4-pro` → `["high","max"]`, then a family match `model_regex = "(?i)deepseek"` that declares **no** capability at all, with the comment "every dimension stays unestablished, which is what 'nobody published a contract for this' means".

**A hypothesis this line must test, not assume.** The owner's screenshots name both `deepseek-v4.1-flash` and `deepseek-v4-flash`. The DeepSeek adapter's exact-model list contains the first and not the second. If the configured id is the second, it matches only the family regex, declares nothing, and therefore resolves to the fallback ladder — which is exactly the reported symptom. This is cheap to settle and it must be settled before any record is regenerated: R001's first work package is to check it against the owner's own configuration and the daemon's catalog.

**The wire path.** `crates/codegg-providers/src/capability.rs::apply_reasoning_capability_policy` forwards the selection to the kernel's `reasoning_capability_notices_neutral`, passing a `ReasoningCapabilityPolicy` chosen by CodeGG. The kernel's neutral capability type is status-only, so it never validates a label; the accepted set is CodeGG's business. The closed corrective's closure record states the shipped dispositions as `unknown → Allow`, `unsupported → WarnDrop`, `mixed → WarnDrop`. **That statement is recorded, not re-verified in this pass** — R001's second work package reads the constructed policy in code before building on it, because the whole line depends on which disposition an undeclared axis actually takes.

**Why this keeps coming back.** The owner's own history: "This has been fixed, overcorrected, broken, several times." The tree shows why. The policy has been driven by outages (fail-closed refused every turn) and by false positives (an unsupported dimension dropped a valid control), and each correction was made where the symptom appeared. No document currently states, in one place, what must be true for a label to be offerable *and* sendable, and no guard fails when that changes.

## 5. Target architecture

- **One provenance rule, enforced twice.** A label is offerable only from the model's record; a label is sendable only from the model's record. `reasoning_options` cannot manufacture one, and the wire path cannot forward one the record did not declare.
- **Unestablished is not a vocabulary.** A dimension nobody published yields no effort options. Offering the known-label ladder to such a model *is* the guess, however it is marked; D1 was answered on 2026-12-04 and closes that door. The only surviving drop path is a stored selection the record no longer declares.
- **Records are generated.** A capture command writes the adapter TOML's reasoning blocks from a provider catalog dump; a `--check` fails when the checked-in file and the capture differ. `build.rs` continues to compile them, unchanged.
- **A named cause for every model.** Each model a user can select either resolves to an exact record or to a record whose `model_regex` is deliberate and dated. A silent fall-through to a declares-nothing family match is the defect R002 removes.

## 6. Dependency graph

```text
R001 declaration is the only offerable set  (invariant; needs decision D1)
    |
    +--> R002 records generated from a captured catalog  (infrastructure)
    |
    `--> R003 non-reversion guard  (invariant; needs R001 landed)
```

R002 does not depend on D1, because generation does not read fallback semantics. R003 cannot proceed alone: it must encode the rule R001 chose, which D1 now fixes.

## 7. Milestones

### R001 — The declaration is the only offerable and sendable set

Class: invariant

Objective: answer D1 and implement it, so that an undeclared label is neither offered as fact nor forwarded to a provider.

Dependencies: none. Decision D1 was answered on 2026-12-04 (§10).

Deliverable boundary: `crates/codegg-protocol/src/provider.rs::reasoning_options`, the policy and the encode path in `crates/codegg-providers/src/capability.rs`, the selector that consumes `fallback`, and the TOML records where a declaration is missing. Not the kernel's `adaptation` decision function.

User or operator value: choosing an effort level cannot make a model call fail because CodeGG invented the level.

Exit conditions: the constructed policy is read and recorded in code (not quoted from a closure record); the `deepseek-v4-flash` / `deepseek-v4.1-flash` question is settled against the owner's configuration, and an exact record for the configured model lands **before** the ladder is removed, so the decision is not delivered as a lost control; a test that an unestablished model offers no effort label at all; a test that an undeclared label supplied to the encoder is refused, so an older frontend cannot put one on the wire; a test that a stored label a model no longer declares degrades with a notice and is not rewritten; the fallback test beside `reasoning_options` is rewritten, with the old and the new expectation quoted; a live lane receipt showing the selector for a declares-nothing model.

Deferred work: none for the offer path. A provider that publishes nothing stays usable — the turn proceeds on the model's own default and nothing refuses — which is the property the previous corrective fixed.

### R002 — Records generated from a captured catalog

Class: infrastructure

Objective: make the reasoning blocks a build artefact of a dated capture, so a model rename cannot silently orphan a record.

Dependencies: none for start; R001 for the shape it generates.

Deliverable boundary: a capture script that reads a provider catalog dump and writes the reasoning blocks; a `--check` mode wired into the quiet gate; exact-model coverage for every selectable model in the opencode_go family; the source date carried into the file.

User or operator value: the ladder a user sees corresponds to what the gateway publishes today, not to what someone typed in November.

Exit conditions: the checked-in assets are reproducible from the capture; `--check` fails on an injected drift and passes on the delivered tree; the owner's configured models each resolve to an exact record or a dated, deliberate family match.

Deferred work: capture automation against the live endpoint (a manual dump is acceptable for the first pass).

### R003 — A guard that cannot silently revert

Class: invariant

Objective: make the rule mechanical, and record the oscillation so the next corrective cannot flip it a fourth time without saying so.

Dependencies: R001.

Deliverable boundary: a guard that fails when `reasoning_options` can return an effort label outside the declared set, and when a record's labels carry no source date; a short decision record naming the dispositions and the reason for each, so a future change is a documented choice.

User or operator value: the fix survives the next release.

Exit conditions: the guard has a `--self-test` that injects the defect and proves rejection; the guard runs in `quick`; the decision record is linked from ADR-0050's supersession note rather than editing ADR-0050.

Deferred work: coverage of providers beyond the families in this repository.

## 8. Cross-cutting requirements

### Storage and migration

A persisted selection is user data. A model that no longer declares the stored label must resolve at turn admission to a visible notice, and the stored value must not be silently overwritten. No schema change.

### Protocol and compatibility

`ReasoningCapabilityDto` and `ReasoningOptionSet` keep their shape; `fallback` keeps its meaning. A peer that publishes no payload keeps reading as "not established".

### Security and authorization

No authorization change. The capability payload grants nothing, and the daemon still refuses at admission.

### Concurrency, cancellation, and recovery

A turn refused at admission must not leave a half-built request; an admitted turn must carry exactly the selection the decision allowed.

### Observability and audit

A drop is a notice with a code (`NOTICE_REASONING_DROPPED`, `NOTICE_REASONING_UNCERTAIN`), not a silent omission. The notices must reach the operator surface.

### Performance and resource use

None material; the records are compiled data.

### Documentation and operations

`architecture/provider.md` and `architecture/model-adapters.md` describe the provenance rule; `docs/providers.md` tells a user what a marked fallback means.

## 9. Verification strategy

- Unit: `reasoning_options` for each of the three axis states, including a supported axis with no labels.
- Integration: a turn whose stored label the model does not declare.
- Negative: an unattributed label must be unofferable, and unreachable on the wire.
- Live: `tui-test` lane against the owner's configured model, showing the selector's contents.
- Regression: the outage the previous corrective fixed must stay fixed — a provider that publishes nothing must still be usable.

## 10. Risks and decision points

- **D1 — answered by the owner on 2026-12-04: option (a), offer nothing.** The owner's definition of the guess is the **offer**, not the transport: "we cannot guess (provide incorrect reasoning levels the user can select) on having known, real per model reasoning levels as the model/provider exposes them." A marked ladder is still an incorrect level a user can select, and a local refusal is that same offer followed by a refusal, so both (b) and (c) were rejected. Unestablished effort axis: no offer. Unestablished budget axis: allowed and forwarded. `Inherit` and `Off` stay available. The decision also names the recurrence: the blanket ladder existed because a missing declaration fell back to `KNOWN_REASONING_EFFORT_LABELS`, so the fix is an exact per-model record plus a guard that fails when the offer can leave the declared set.
- **Risk — the oscillation.** Every prior correction was made at the symptom. If D1 is not written down before R001 is implemented, R004 will be this document again.
- **Risk — an unverified premise.** The shipped dispositions are quoted from a closure record, not re-read. R001's second work package exists for that reason and must precede any code change.

## 11. Completion definition

Closed when the declaration alone determines both what is offered and what is sent; a captured catalog regenerates the records with a passing `--check`; a guard with a self-test prevents the rule from silently reverting; and a model that declares nothing offers nothing, with no fallback ladder anywhere in the selector.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| R001 declaration only | closed | `plans/implementation/provider-reasoning-metadata-truthfulness-corrective/001-the-declaration-is-the-offer.md` | `plans/closure/provider-reasoning-metadata-truthfulness-corrective/001-status.md` | none |
| R002 generated records | closed | `plans/implementation/provider-reasoning-metadata-truthfulness-corrective/002-records-from-a-captured-catalog.md` | `plans/closure/provider-reasoning-metadata-truthfulness-corrective/002-status.md` | none |
| R003 non-reversion guard | closed | `plans/implementation/provider-reasoning-metadata-truthfulness-corrective/003-the-guard-that-cannot-silently-revert.md` | `plans/closure/provider-reasoning-metadata-truthfulness-corrective/003-status.md` | none |

## Source verification

2026-12-04 — read against `feat-auto-20261128-eff72923` at `7ea5d47b7`. Read directly: `reasoning_options` and `ReasoningCapabilityAxis::is_supported` in `crates/codegg-protocol/src/provider.rs`; `apply_reasoning_capability_policy` and `wire_intent` in `crates/codegg-providers/src/capability.rs`; the capability and resolution modules in `crates/codegg-core/src/model_profile/`; the `opencode_go` and `opencode_go_deepseek` adapter assets. **Not** re-read: the constructed `ReasoningCapabilityPolicy` value, whose dispositions are quoted from `plans/closure/provider-reasoning-admission-corrective/001-status.md` and flagged for verification in R001.

2026-12-04 (decision D1 recorded, on the owner's instruction) — re-read on the same branch at `1c40b84cb`: `crates/codegg-protocol/src/provider.rs::reasoning_options`, its three `fallback = true` arms returning `KNOWN_REASONING_EFFORT_LABELS`, and the test beside it that asserts the fallback offers every known label; `crates/codegg-core/assets/model-adapters/opencode_go_deepseek.toml` (exact records for `deepseek-v4.1-flash` and `deepseek-v4-pro`, and the declares-nothing `(?i)deepseek` family match). **Still not re-read:** the constructed `ReasoningCapabilityPolicy` value, which R001 verifies before changing code.

2026-12-05 (status reconciliation) — re-read the three milestone closure records' first Status: lines and the record links in the §12 table for this edit; no production source was re-read.
