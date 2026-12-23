# Agent media milestone P002 — Tool media attachments

Status: implemented — closed; closure record `plans/closure/agent-media-and-browser/002-status.md`.
Repository baseline: `809d841f2`

Source roadmap: `plans/subsystems/agent-media-and-browser-roadmap.md` §7 P002
Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#25-tui-target-behavior`

Applicable ADRs:

- ADR-0082 — decisions 4 (a tool may return attachments), 5 (a user-role media message after the tool message), 6 (bounds), 7 (visible withholding), 10 (artifacts are the one home) and 11 (the text account stays complete) are this milestone.
- ADR-0054 — the daemon owns provider-visible history. The message this milestone appends is history, and its durable form is a handle, not bytes.
- ADR-0053 — the projection is the published read model. The media part is added there and read by every frontend.
- ADR-0003 — context epochs and artifacts. Attachments join the existing artifact and handle space rather than a second store.

Primary class: capability

Depends on: P001 (the capability record and its request projection).

## 1. Objective

Let a tool return bounded media beside its text, store the bytes once as a session artifact, and append exactly one provider-visible user message carrying the media when the selected model supports its kind — or a truthful text notice when it does not.

The milestone's first consumer is `read`: an image or a PDF stops being base64 text and becomes a media part. Its second is P005's screenshot. Both use the same path.

## 2. Why this milestone is ready

- `StructuredToolResult` already exists as the rich tool outcome and is returned by 46 override sites; it has room for a new field without changing `Tool::execute` or any test double (`src/tool/backend.rs`).
- The projection already centralizes what the model sees (`src/context/projection.rs`), and the loop has exactly one place where the tool result becomes a message (`src/agent/loop.rs`).
- The canonical message type already has `Message::User { content: Vec<ContentPart> }` and the wire already encodes an image data URI (`crates/codegg-providers/src/provider_core.rs`, `crates/codegg-providers/src/wire.rs`).
- The artifact store already carries `ArtifactKind::Image` and a handle space (`src/context/artifact.rs`).
- P001 supplies `wire_policy.media` on the request, so the gate has one source.

## 3. Current implementation evidence

- `StructuredToolResult { output, success, value, provenance }` (`src/tool/backend.rs`).
- `ToolOutputProjection { model_text, summary, status, detected_kind, touched_files, commands_run, test_results, unresolved_errors }` (`src/context/projection.rs`).
- `Message::Tool { tool_call_id: Arc<String>, content: Arc<String> }` and `Message::User { content: Vec<ContentPart> }`; `ContentPart` is `Text` or `Image` (`crates/codegg-providers/src/provider_core.rs`).
- The loop builds `proj`, pushes `Message::Tool` into the tracker and the request, and continues (`src/agent/loop.rs`).
- `read` returns `[{mime} base64 attachment]` plus base64 for images and PDFs (`src/tool/read.rs`).
- `ImageTool` answers with `ImageResponse { created, data: [{ url, b64_json, revised_prompt }] }` as **text**, so a generated image is a base64 string in the transcript rather than an attachment. It is registered as `crate::tool::image::ImageTool::default()` (`src/tool/image.rs`, `src/tool/mod.rs`).
- `PartData` has `Text`, `Reasoning`, `ToolCall`, `ToolResult` with an `output`, `Image { url }` and `File { ... }` (`crates/codegg-protocol/src/dto.rs`).
- The TUI has a feature-gated image component that nothing in the transcript path references (`crates/codegg-tui/src/components/image.rs`).

## 4. Invariants that must not regress

1. **The tool message is text and stays text.** Its bytes do not change because an attachment exists.
2. **One media message per tool result.** One `Message::User` carrying the caption and every accepted part, immediately after the tool message. Never interleaved between tool calls.
3. **The gate is the only withholding reason.** Capability `Unsupported` or `Unknown` withholds; nothing else may drop an attachment silently.
4. **Withholding is text, and it precedes the media message.** The notice is appended to `proj.model_text` before the tool message is pushed, so the model reads a coherent pair.
5. **Bytes are stored once.** The artifact store owns them; the projection carries a handle and metadata.
6. **Caps are enforced by the harness, not trusted from the tool.** A tool that returns ten attachments gets four, with a notice naming the rest.
7. **Screenshots are resized before they leave the process.** The long edge cap is a constant, and the caption says when it was applied.
8. **`read` never returns base64 again.** Not for images, not for PDFs.
9. **A text-only model still learns what happened.** The text account names the artifact, its kind and its size.

## 5. Scope

In:

- `ToolAttachment` and `StructuredToolResult.attachments`;
- `ProjectedAttachment` and `ToolOutputProjection.attachments`;
- `ArtifactKind::{Audio, Video, Document}` and the artifact write for an attachment;
- the history append in `src/agent/loop.rs`, gated on `wire_policy.media`;
- `ContentPart::Audio` and `ContentPart::Document`, and the DTO media part;
- `read`'s image and PDF branches;
- `ImageTool`'s `b64_json` response;
- the TUI placeholder line for a media part;
- the caps and the downscale.

Out:

- provider-specific encodings beyond what `wire.rs` already does for images (P003);
- MCP parsing (P004);
- inline terminal image rendering (P006 polish);
- audio or video capture;
- any change to `Tool::execute` or to the tool trait's signature;
- any change to `webfetch` or to the SSRF policy.

## 6. Required production changes

**Workspace dependency.** Promote `image` to `[workspace.dependencies]` with `default-features = false, features = ["png", "jpeg"]` and depend on it from the root package. It is already a direct dependency of `codegg-tui`; this makes one version authoritative. Record the feature and the new dependency surface in the closure record.

**Providers (`crates/codegg-providers`).**

- `provider_core.rs`: `ContentPart::Audio { media_url: MediaUrl }` and `ContentPart::Document { media_url: MediaUrl, name: Option<String> }`; `MediaUrl { url: String }`. Video travels as a `Document` whose media type is `video/*`, per ADR-0082 decision 9.
- `wire.rs`: map `Audio` to `CanonicalBlockKind::Audio` and `Document` to `CanonicalBlockKind::Document` with a `MediaSource`. The existing `Image` mapping is unchanged.
- Every exhaustive match on `ContentPart` gains the new arms: `advisor.rs`, `semantic_router.rs`, `agent/turn_runtime.rs`, `context/tool_hash.rs`, `context/plan.rs` and `context/rollover.rs`. Their behavior is "not text", except `rollover.rs` which maps to the DTO part.

**Core (`src`).**

- `src/tool/backend.rs`: `pub struct ToolAttachment { pub kind: MediaKind, pub media_type: String, pub bytes: Vec<u8>, pub name: Option<String> }`; `StructuredToolResult.attachments: Vec<ToolAttachment>`, defaulted empty.
- `src/context/artifact.rs`: `ArtifactKind::{Audio, Video, Document}`.
- `src/context/projection.rs`: `pub struct ProjectedAttachment { pub handle: String, pub kind: MediaKind, pub media_type: String, pub bytes_len: usize, pub width: Option<u32>, pub height: Option<u32>, pub name: Option<String>, pub resized: bool }`; `ToolOutputProjection.attachments: Vec<ProjectedAttachment>`.
- `src/agent/media.rs` (new): the caps, `fn accept(attachments, capability) -> (accepted, withheld)`, `fn downscale(image) -> Vec<u8>` and `fn caption(attachment, context) -> String`.
- `src/agent/loop.rs`: build the accepted and withheld split before pushing `Message::Tool`; append the withheld notice to `proj.model_text`; after the tool message, push one `Message::User` with the caption and the accepted parts.
- `src/tool/read.rs`: image and PDF branches return a `ToolAttachment` plus a one-line text summary; the base64 branch is deleted, not gated.
- `src/core/daemon_commands.rs` and `src/context/rollover.rs`: the DTO mapping for the new parts.

**Protocol (`crates/codegg-protocol`).**

- `ContentPart::Audio` and `ContentPart::Document` beside `Image`.
- `PartData::Media { media_type, handle, name, width, height }` — the durable projection part carries the handle, never the bytes.

**Frontend (`crates/codegg-tui`).**

- The transcript renders one placeholder line per media part: `[image 1440x900 ctx://...]`, `[document application/pdf 84 KB ctx://...]`. No inline protocol rendering in this milestone.

**Docs and example.** As §12.

## 7. Ordered work packages

### A. The attachment type and the caps

Intent: the types and their bounds, testable with no provider and no loop.

Changes: `ToolAttachment`, `ProjectedAttachment`, `src/agent/media.rs`, the constants.

Acceptance: table tests for the four caps; a test that five attachments yield four accepted and one withheld with a notice naming it; a test that a 4000 px image is resized to a 1568 px long edge and flagged `resized`.

### B. Artifacts

Intent: one write per attachment, one handle, no duplicate bytes.

Changes: the new `ArtifactKind` variants and the write path in the loop.

Acceptance: a test that one tool result with two attachments writes two artifacts with distinct handles; a test that the projection's handle resolves to the same bytes.

### C. The history append and the gate

Intent: exactly one user media message, gated on capability, with the notice in the text.

Changes: `src/agent/loop.rs`.

Acceptance: a test that a supported image yields the tool message followed by one user message, with the tool message unchanged; a test that an `Unknown` capability yields the tool message only and a notice in its text; a test that two tool results in one turn yield two separate media messages in call order.

### D. ContentPart and the wire

Intent: audio and document parts exist and encode; the existing image path is untouched.

Changes: `ContentPart` variants, `wire.rs` arms, the match arms listed in §6.

Acceptance: `cargo test -p codegg-providers` green; a golden body test for a document part; the existing image body test unchanged.

### E. read

Intent: the base64 branch is gone and the tool is more useful.

Changes: `src/tool/read.rs`.

Acceptance: a test that reading a PNG returns one attachment and a text line naming its dimensions; a test that reading a PDF returns one document attachment and a text line naming its size; a test that no output contains `base64`.

### F. Projection and frontend

Intent: the same fact reaches the TUI and the desktop.

Changes: `PartData::Media`, the DTO mapping, the TUI placeholder.

Acceptance: a render test for the placeholder at 100 and 40 columns; a round-trip test that `PartData::Media` serializes and deserializes with its handle and without bytes.

### G. `ImageTool`

Intent: a generated image becomes an attachment instead of a base64 string, through the same path `read` uses.

Changes: `src/tool/image.rs`.

Acceptance: a test that a `b64_json` response returns one image attachment and a text line naming its dimensions, with no `base64` substring in the output; a test that a `url`-only response returns the URL as text and **no** attachment, because fetching that URL is not this tool's authority and a second fetcher is how an SSRF check gets bypassed.

## 8. Failure, cancellation, restart and contention semantics

- An artifact write failure withholds that attachment with a notice naming the error class. It does not fail the tool: the text output is the model's record of what happened.
- A downscale failure withholds the image with a notice. It never sends the original bytes as a fallback.
- A media type the harness cannot classify is refused at the tool boundary with a typed error and no artifact. A tool may not smuggle bytes through an untyped payload.
- The per-turn budget is checked as each tool result is delivered. The fifth attachment in a turn is withheld with a notice, not queued for the next turn.
- A daemon restart loses the in-flight message exactly as it loses any in-flight tool result. The artifact is already durable and the handle is stable.
- A model switch resolves a new capability for the next turn. Nothing re-evaluates capability mid-turn.
- Concurrent tool results in one batch are delivered in call order, each followed by its own media message. There is no cross-result merging.
- No contention: one writer per tool result, one artifact per attachment, one handle space.

## 9. Compatibility and migration

- No database migration. Artifact kinds are enum variants and the artifact store already exists.
- `PartData` is tag-discriminated. A new `media` variant is a same-version protocol change; verify whether an older reader fails or falls back, record the answer, and state in the closure record which client versions can read it.
- `ArtifactKind` gains variants. A downgraded daemon reading a new kind must be understood, not assumed. Record the behaviour.
- The durable form of an attachment is its handle. The request materialises bytes from the artifact store at build time. If the replay path instead persists inline bytes, stop at §14 before shipping.
- `read`'s output shape changes. Any documentation, prompt or test that quotes the base64 form is updated in this milestone, and the closure record quotes the old and new expectations for every assertion it rewrites.
- No config key is added.

## 10. Required tests

Focused:

- `src/agent/media.rs`: the four caps, the resize, the caption, the withheld list.
- `src/tool/read.rs`: the image and PDF branches, and the absence of the base64 form.
- `src/tool/image.rs`: a `b64_json` response yields one attachment; a `url`-only response yields text and no attachment.
- `crates/codegg-providers/src/wire.rs`: the document and audio mappings.

Integration:

- one tool result with a supported image produces the tool message and one user message in order;
- one tool result with an unknown capability produces the tool message only, with a notice in its text;
- one tool result with five attachments produces four accepted and one withheld;
- two tool results in one batch produce two media messages in call order.

Render:

- a TUI member rendering the placeholder for an image and a document at 100 and 40 columns.

Non-regression:

- the existing image body test in `wire.rs` unchanged;
- the tool batch dispatch tests unchanged;
- any `read` test asserting the base64 shape is rewritten deliberately, with both expectations quoted in the closure record.

## 11. Required verification commands

    cargo test --lib agent::media
    cargo test --lib tool::read
    cargo test -p codegg-providers
    cargo test -p codegg-protocol
    cargo test -p codegg-tui --test tui_render -- media_placeholder
    scripts/verify.sh quick
    scripts/verify.sh scoped

Report each command's actual result. A command not run is reported as not run.

## 12. Documentation updates

- `architecture/tool.md` — the tool outcome gains attachments; the caps; the rule that the tool message stays text.
- `architecture/context-ledger.md` — the new artifact kinds and the handle-not-bytes rule for durable parts.
- `docs/tools.md` — `read`'s new behaviour for images and PDFs.
- `docs/tui.md` — the media placeholder line and what it names.
- `architecture/provider.md` — the `ContentPart` audio and document members.
- `codegg.example.jsonc` — no change.

## 13. Acceptance criteria

1. Reading a PNG returns one attachment and a text summary; the model receives an image when its capability is `Supported`.
2. Reading a PDF returns one document attachment and a text summary; the model receives a document when its capability is `Supported`.
3. When the capability is `Unknown` or `Unsupported`, the tool message contains a notice naming the kind and the handle, and no media message is appended.
4. A tool returning five attachments delivers four, and the notice names the withheld one.
5. An image wider than 1568 px is downscaled, and its caption records the original dimensions.
6. The tool message is byte-identical to what the same tool produced before this milestone, apart from an appended notice when something was withheld.
7. The projection carries the handle, and a frontend renders a placeholder naming the kind, the size and the handle.
8. No tool output contains base64 image or PDF data after this milestone.

## 14. Stop conditions

- the replay path persists inline media bytes into durable history — stop and define handle-based replay before shipping;
- the DTO cannot carry a handle without a second store — stop and name the two stores;
- the TUI transcript cannot render one placeholder line without a second line model — stop and name the conflict;
- an older client cannot read a new `PartData` variant and mixed-version clients must be supported — stop and propose the fallback shape;
- `read`'s text summary cannot fit the tool output budget at the default projection limit — do not truncate the notice; propose a shorter summary with the budget in hand.

## 15. Closure evidence required

- the test names and results for §10, with the exact commands from §11;
- one stored artifact handle from a real read, with its kind, media type and byte length;
- one rendered frame showing the placeholder;
- the answers to the three compatibility questions in §9;
- the rewritten assertions with their old and new expectations;
- a closure record at `plans/closure/agent-media-and-browser/002-status.md` listing every criterion above as met or not met.

## 16. Handoff notes

- Read the loop's tool-result block end to end before editing. The artifact write, the projection, the tracker and the request push are one sequence, and the media message belongs after the tool message, not inside it.
- Do not add a second message for each attachment. One message, several parts.
- The capability comes from `request.context.wire_policy`. Do not re-resolve it in the loop.
- `read` deleting its base64 branch is the point of the milestone. A branch kept behind a flag is a second behaviour nobody tests.
- `image` is already in the workspace through `codegg-tui`. Promote it rather than adding a second version.
