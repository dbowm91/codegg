# Agent media milestone P003 — Provider media encoding

Status: implemented — closed; closure record `plans/closure/agent-media-and-browser/003-status.md`.
Repository baseline: `809d841f2`

Source roadmap: `plans/subsystems/agent-media-and-browser-roadmap.md` §7 P003
Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`

Applicable ADRs:

- ADR-0082 — decisions 1, 2, 3 and 6 are this milestone's contract: a typed capability, resolved once per turn, with a provider bound enforced before the call.
- ADR-0050 — reasoning capability is resolved by record, not by asking the provider mid-encode. This milestone follows the same rule for media and adds no third resolver.

Primary class: infrastructure

Depends on: P001 (the record) and P002 (the parts that carry media).

## 1. Objective

Encode image, document, audio and video parts for each provider family, within that family's documented bound, and refuse a part the capability record does not support with a typed error instead of a provider rejection halfway through a turn.

The milestone completes the pipeline P002 starts: after it, an image reaches Anthropic, Bedrock, OpenAI, the Responses API and Gemini in each family's own shape, and a document reaches the families that accept one.

## 2. Why this milestone is ready

- `wire.rs::content_block` already turns a `ContentPart` into a canonical block with a `MediaSource`; the canonical IR has `Image`, `Document` and `Audio` kinds and a media type.
- Each family already has an encoder that consumes canonical blocks: `anthropic.rs`, `bedrock.rs`, `google.rs`, `openai_compatible.rs`, `responses_api.rs`.
- `ProviderError::api(code, message)` is the established typed refusal, used by discovery in `google.rs`.
- `crates/codegg-providers/src/request_budget.rs` already owns a per-request budget concern; the byte ceiling belongs beside it rather than in a new module.
- P002 guarantees the encoder never sees an unsupported part in a well-behaved turn, so this milestone's refusal is an assertion, not a user path.

## 3. Current implementation evidence

- `CanonicalBlockKind` has `Image`, `Document` and `Audio` and no `Video`; `MediaSource` carries `media_type`, `data`, `uri`, `detail` and `file_id`.
- `content_block` builds a `MediaSource` from a data URI and stores a non-data URI in `uri` (`crates/codegg-providers/src/wire.rs`).
- Images are the only media any family currently encodes for a model request; audio and document parts do not exist yet (P002 adds the type).
- `ProviderWirePolicy.media` carries the resolved record (P001).
- The provider limits that matter, read 2026-12-04: Anthropic 10 MB base64 per image on the API and 5 MB on Bedrock, and an oversized image returned to a browser or computer-use tool is rejected rather than downscaled; Gemini bounds a whole inline request, images included, to 20 MB.

## 4. Invariants that must not regress

1. **The capability is the gate, not the encoder.** An encoder that receives an unsupported part returns a typed error naming the code, the kind and the model; it never drops the part silently.
2. **One bound per family, in one place.** The byte and count ceilings live in one table, not as literals in five encoders.
3. **A bound is checked before the request is sent.** No family discovers an oversized payload from a provider error.
4. **The image path stays byte-compatible.** An existing user image produces the same body it does today.
5. **No provider-specific field leaks into the canonical IR.** `detail` stays in `MediaSource` and is applied only where a family accepts it.
6. **Video is a document with a video media type.** No family claims video support it does not have.
7. **A text-only model is never sent a media part.** The gate is P002's; this milestone asserts it.

## 5. Scope

In:

- the canonical mapping for `Audio` and `Document` in `wire.rs`;
- the family encoders and their bound table;
- the typed refusal;
- golden request-body tests per family;
- the Gemini total-request budget.

Out:

- capture, resizing or re-encoding (P002 owns the resize);
- MCP parsing (P004);
- the browser (P005);
- file uploads, the Files API, or provider-side file IDs;
- any change to the text path, the tool path or the capability record.

## 6. Required production changes

**The bound table.** In `request_budget.rs` (or a sibling `media_bounds.rs` if that module's contract does not fit), one table keyed by family:

| Family | Image | Document | Audio | Video |
|---|---|---|---|---|
| Anthropic | base64, 10 MB on the API and 5 MB on Bedrock | `application/pdf` | unsupported | unsupported |
| Bedrock Converse | image block, 5 MB | document block | unsupported | unsupported |
| OpenAI chat completions | `image_url` data URI | unsupported | `input_audio` on audio models | unsupported |
| Responses API | `input_image` | `input_file` | `input_audio` | unsupported |
| Gemini | `inline_data` | `inline_data` | `inline_data` | `inline_data` with a `video/*` type |

A family bound is a ceiling under P002's cap, never above it: the effective limit is the smaller of the two.

**Canonical mapping (`wire.rs`).**

- `ContentPart::Audio` maps to `CanonicalBlockKind::Audio` with a `MediaSource`.
- `ContentPart::Document` maps to `CanonicalBlockKind::Document` with a `MediaSource` and keeps the media type verbatim, which is how a video part travels.
- `detail` is populated only for families that accept it.

**Encoders.**

- Each family maps the canonical block to its own wire member and consults the bound table before serialising.
- A part the record does not support returns `ProviderError::api("media_capability_mismatch", ...)` naming the kind, the model and the family.
- A part over the family's bound returns `ProviderError::api("media_too_large", ...)` with the measured size and the limit.
- Gemini sums every inline part plus the text and system payload against the 20 MB request budget before serialising.

**The gate assertion.**

- The encoder reads `request.context.wire_policy.media` and asserts `Supported` for each part it encodes. This is an assertion against a harness bug, not a user-facing check.

## 7. Ordered work packages

### A. The bound table

Intent: one place that answers "how large may this part be for this family".

Changes: the table and its accessor.

Acceptance: a table test per family and kind; a test that the effective limit is `min(cap, family)`.

### B. Canonical audio and document

Intent: the two new parts reach the canonical IR with their media types intact.

Changes: `wire.rs`.

Acceptance: a unit test per member; an unchanged image test.

### C. Anthropic and Bedrock

Intent: image and document in the two shapes that already carry images.

Changes: `anthropic.rs`, `bedrock.rs`.

Acceptance: golden bodies for an image and a document; a 6 MB image is refused for Bedrock and accepted for Anthropic; an audio part is refused with the typed code.

### D. OpenAI chat and the Responses API

Intent: images unchanged, documents refused where the grammar has no member, audio only on a model whose capability says so.

Changes: `openai_compatible.rs`, `responses_api.rs`.

Acceptance: golden bodies; a document on the chat path returns `media_capability_mismatch`; the existing image body test is unchanged.

### E. Gemini

Intent: every kind in `inline_data`, with the 20 MB request budget enforced.

Changes: `google.rs`.

Acceptance: golden bodies for image, audio and a video-typed document; a request whose parts sum over 20 MB is refused before dispatch.

### F. The refusal surface

Intent: a capability or size failure is a typed, diagnosable error.

Changes: the two error constructors' call sites and their message text.

Acceptance: a test asserting the code string, the kind and the model appear in the error; a test that no family silently omits a part.

## 8. Failure, cancellation, restart and contention semantics

- A refusal happens before the HTTP request is built, so it spends no tokens and leaves no partial turn.
- A retry does not re-encode; the body is built once per attempt from the same canonical blocks.
- A provider 4xx that names a media limit is surfaced verbatim and is not retried; the retry policy's classification of 4xx already owns that.
- No shared mutable state: the bound table is immutable and the encoding is per-request.

## 9. Compatibility and migration

- No migration and no protocol change.
- The image body for every family is byte-identical to the baseline; the golden tests pin it.
- `MediaSource` gains no field.
- `detail` remains unused for families that do not accept it; nothing is added to the canonical IR for a provider quirk.

## 10. Required tests

Focused:

- the bound table;
- the canonical mapping for audio and document;
- the two typed errors.

Integration:

- golden bodies per family for image, document, audio and a video-typed document, each asserted byte-for-byte against a stored fixture;
- a Gemini request that exceeds the inline budget is refused.

Non-regression:

- the existing image body tests unchanged in every family;
- the request-budget tests unchanged.

## 11. Required verification commands

    cargo test -p codegg-providers --lib media_bounds
    cargo test -p codegg-providers
    cargo test -p codegg-providers --lib wire
    scripts/verify.sh quick
    scripts/verify.sh scoped

Report each command's actual result. A command not run is reported as not run.

## 12. Documentation updates

- `architecture/provider.md` — the family media matrix, the effective-limit rule, and the two error codes.
- `docs/providers.md` — which media kinds a provider accepts, in user terms.
- `docs/tools.md` — no change.

## 13. Acceptance criteria

1. An image reaches every family that accepts images in that family's existing shape, byte-identically to the baseline.
2. A PDF reaches Anthropic, Bedrock, the Responses API and Gemini; the OpenAI chat path refuses it with `media_capability_mismatch`.
3. An audio part is encoded for Gemini and for an OpenAI audio model, and refused elsewhere with the typed code.
4. A video-typed document is encoded for Gemini only.
5. A 6 MB image is refused for Bedrock and accepted for Anthropic, with the measured size in the error.
6. A Gemini request whose parts exceed 20 MB is refused before dispatch.
7. No family path can silently omit a part it received.

## 14. Stop conditions

- a family's encoder cannot express a part without changing the canonical IR — stop and state which field is missing;
- the effective-limit rule would send a payload the provider documents as rejected — stop and lower the cap, do not rely on the provider error;
- `MediaSource` cannot carry a document's name without a second field — leave the name out; it is not required for correctness;
- a golden body reveals that the baseline image encoding differs by family — record the difference and pin it before adding new kinds.

## 15. Closure evidence required

- the test names and results for §10, with the exact commands from §11;
- the stored golden fixtures, one per family and kind;
- the measured sizes used in the bound tests;
- a closure record at `plans/closure/agent-media-and-browser/003-status.md` listing every criterion above as met or not met.

## 16. Handoff notes

- Read `wire.rs::content_block` first. It is the single canonical construction site; a second one is how two encodings drift apart.
- Do not put a byte literal in an encoder. Add a row to the bound table.
- The refusal is an assertion against a harness bug. Keep the message diagnostic, not user-facing prose.
- Gemini sums the whole request. A part-count check is not a budget check.
- The OpenAI chat grammar has no document member. Do not emulate one by inlining a PDF as text.
