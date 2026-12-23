# Agent media and browser surface

Status: active — six milestones: P001–P004 closed, and P005 and P006 conditionally closed on the one credential-bound screenshot-to-model description while every local browser and review gate is evidenced.

Long-term references:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md` §4.2 (Explicit ownership)

Related ADRs:

- ADR-0082 (accepted 2026-12-04) — media is a capability-gated tool outcome. P001 through P004 implement it.
- ADR-0083 (accepted 2026-12-04) — browser authority is public egress by default, restriction opt-in. P005 and P006 implement it.
- ADR-0050 (accepted) — per-model reasoning capability is an authoritative record. P001 follows that shape for media rather than inventing a second one.
- ADR-0053 (accepted) — the projection is the daemon's published read model. P002 adds a media part there and nowhere else.
- ADR-0054 (accepted) — the daemon owns provider-visible history. The media message P002 appends is history.

## 1. Purpose and ownership boundary

Owns: how CodeGG transports non-text content between a tool, the model and a frontend; what a model is known to accept; and the built-in browser surface that produces the first useful media.

Specifically:

1. a per-model media capability record with four axes and three states, resolved once per turn;
2. a tool outcome that can carry bounded attachments beside its text;
3. provider encodings for image, document, audio and video, gated on capability;
4. MCP media passthrough, so an `image` or `audio` block is not discarded;
5. a session-owned browser with a public-egress default and an opt-in `local_only` mode;
6. the frontend review loop that uses it — load, look, change, look again.

Does not own: the provider catalog or connection lifecycle; the scheduler; the context projection's token accounting (P002 supplies a cost, it does not change the budget); the TUI's image protocol; theme work; MCP server installation or Node provisioning.

## 2. Work classification

### Invariants

- A capability that is unknown is never sent as if it were supported.
- A withheld attachment is reported in text; nothing is silently dropped.
- Media never travels inside a tool-result string.
- The tool message remains the complete text account of what the tool did.
- One artifact store, one handle space, one place where bytes live.
- The browser is a broker tool; it is not a second execution path and it writes no repository files.
- A page is data. Nothing in a page is an instruction.

### Capabilities

- a model with vision sees a screenshot the agent took;
- an agent verifies a deployed page, not just a local file;
- an MCP server that returns an image produces a visible image;
- a text-only model receives a truthful description of the same event.

### Infrastructure

- `MediaCapabilities` and its resolution; the reviewed catalog and the config override;
- `StructuredToolResult.attachments`, the projection field and the artifact kinds;
- provider encoders and their bounded payloads;
- `McpToolCallResult.attachments`;
- the browser service, its process admission, its egress policy and its binary resolution.

### Polish

- screenshot captions, viewport presets, console and network summaries, the review-loop skill.

## 3. Non-goals

- Image generation. The `image` tool is a DALL-E adapter and is out of scope; the owner asked for consumption, not generation.
- Video generation, transcoding or frame extraction. Video is a pass-through kind with a capability gate.
- Speech output, transcription and voice input.
- A general-purpose CDP escape hatch exposed to the model. `evaluate` is page JavaScript, bounded and approval-gated; raw CDP is not a tool.
- Replacing the SSRF policy for `webfetch`, `fetch` or MCP remote transports.
- Authenticated browsing with the user's own profile. It is an open decision, not a milestone.

## 4. Current state evidence

Measured at `809d841f2` unless stated otherwise.

- `Tool::execute` returns `Result<String, ToolError>`; `execute_structured` returns `StructuredToolResult` and has 46 override sites across 43 files in `src/` (`src/tool/mod.rs`, `src/tool/backend.rs`).
- `read` returns images and PDFs as base64 text (`src/tool/read.rs`); the TUI has an image component (`crates/codegg-tui/src/components/image.rs`, feature `image`) that nothing in the transcript path references.
- The canonical message type has `User { content: Vec<ContentPart> }` with `Text` and `Image` only; the canonical image encoder already builds a `MediaSource` (`crates/codegg-providers/src/provider_core.rs`, `crates/codegg-providers/src/wire.rs`).
- `McpToolCallResult` has `text` and `structured` only; `call_tool_structured_with_meta` ignores non-text blocks, and an image-only result becomes an empty string (`src/mcp/mod.rs`, `src/mcp/local.rs`).
- `ModelInfo.supports_vision` is persisted on `provider_connection_models` and set to `false` by discovery with the comment that false means unknown (`crates/codegg-providers/src/provider_core.rs`, `crates/codegg-providers/src/google.rs`, `crates/codegg-core/src/session/schema.rs`).
- The tool-result insertion site pushes `Message::Tool` and then continues (`src/agent/loop.rs`).
- The pinned `eggpool-wire` IR at `9ac6a131` has `Image`, `Document` and `Audio` block kinds, and no `Video`.
- `ProcessKind::ManagedProcess` exists; `BUILTIN_PROCESS_CAPABILITIES` is guard-maintained (`crates/codegg-core/src/process_admission.rs`, `src/tool/process_capability.rs`).
- Two passive browser packages exist and are not loaded automatically; the MCP companion runs `npx --no-install` and the repository bundles no Node, Playwright or Chromium (`docs/playwright.md`).
- `chromiumoxide` 0.9.1 is the maintained async CDP client: `Page::screenshot`, `Element::screenshot`, `BrowserConfig::chrome_executable`, `HeadlessMode::{False, True, New}`, WebSocket transport only, shared default profile directory. `headless_chrome` 1.0.22 is synchronous and uses the same transport.
- Chrome for Testing Stable 158.0.8127.107 publishes `chrome-headless-shell` for `mac-arm64` and the other platforms; no version-root `SHA256SUMS` object exists.

## 5. The pipeline

    tool produces bytes
      -> StructuredToolResult.attachments (bounded, typed)
      -> session artifact store (one handle per attachment)
      -> ToolOutputProjection.attachments (handle + media type + size)
      -> capability gate (resolved once per turn)
      -> Message::User(caption + media)   or   text notice
      -> provider encoder (per-family bounds)
      -> projection media part (frontend renders the same bytes)

Two properties make this safe to build incrementally. The gate sits between the projection and the message, so a tool can ship before every provider encoder exists; and the artifact handle is stable, so a withheld attachment can still be described and later retrieved.

Capability resolution:

    explicit config override
      > reviewed catalog entry
      > provider discovery, where advertised
      > Unknown

`Unknown` resolves to withheld. The record is daemon-owned and lives beside the provider connection catalog; it is not recomputed per request.

## 6. Key surfaces

| Surface | Path | Milestone |
|---|---|---|
| Capability record and catalog | `crates/codegg-providers/src/media_capability.rs` (new) | P001 |
| Config override | `[provider.<id>.models.<model>.capabilities]` | P001 |
| Tool outcome | `StructuredToolResult.attachments`, `src/tool/backend.rs` | P002 |
| Projection | `ToolOutputProjection.attachments`, `src/context/projection.rs` | P002 |
| History append | `src/agent/loop.rs`, after `Message::Tool` | P002 |
| Protocol parts | `crates/codegg-protocol/src/dto.rs` | P002 |
| Encoders | `crates/codegg-providers/src/wire.rs` and the family modules | P003 |
| MCP result | `McpToolCallResult.attachments`, `src/mcp/local.rs`, `src/mcp/remote.rs` | P004 |
| Browser service | `src/browser/` (new) | P005 |
| Browser tools | `browser`, `browser_act` | P005 |
| Egress policy | `[browser]` config, `src/browser/policy.rs` | P005 |
| Review loop | `docs/browser.md`, a skill | P006 |

## 7. Milestones

### P001 — Model media capability

Intent: a durable, overrideable, four-axis record, resolved once per turn, with `Unknown` distinct from `Unsupported`.

Exit: a test proves `Unknown` withholds and an override wins; the catalog covers every provider family in `crates/codegg-providers/src/`; the precedence table covers override, catalog, discovery and default.

Depends on: nothing.

### P002 — Tool media attachments

Intent: a tool can return bounded attachments; the harness appends one user media message; the projection carries a media part; `read` stops returning base64.

Exit: an image tool result produces exactly one user media message and an unchanged tool message; an oversized image is downscaled with the caption saying so; a text-only model receives a notice naming the handle.

Depends on: P001 for the gate type.

### P003 — Provider media encoding

Intent: image, document, audio and video encoded per family, bounded before the call, with a typed refusal rather than a provider error.

Exit: golden request bodies per family; an oversized payload is refused before dispatch with a typed error; a capability mismatch cannot reach the wire.

Depends on: P001, P002.

### P004 — MCP media passthrough

Intent: `image` and `audio` content blocks and blob resources become attachments; the empty-result defect is closed.

Exit: an image-only MCP result yields an image and a caption, not an empty string; the byte and count caps hold; both local and remote clients share one parser.

Depends on: P002.

### P005 — Browser surface and egress

Intent: a session-owned browser with public egress by default, an opt-in `local_only` mode, split read and act tools, and verified binary provisioning.

Exit: a public URL renders and screenshots; `local_only` refuses a public host and allows an allowlisted one; `file:` is refused; the process is admitted as `ManagedProcess` and killed at session end; no repository file is written.

Depends on: P002 for the vision path; P004 is independent.

### P006 — Frontend review loop

Intent: the workflow that makes the surface useful — start the dev server, load, screenshot at desktop and mobile widths, read console and network errors, change code, screenshot again; plus the design checks that do not need a model's judgement.

Exit: a fixture page with a known layout defect is detected and fixed in one turn; the loop is documented in `docs/browser.md` and encoded in a skill; the deterministic checks (console clean, no horizontal overflow at 375 px) are tools, not prompt text.

Depends on: P005.

## 8. Open questions and risks

- **Video has no canonical kind.** `eggpool-wire` has `Document` and `Audio` and no `Video`. P001 carries video as a document with a `video/*` media type; a future upstream revision is a mapping change. Do not add a local variant that disagrees with the pinned IR.
- **A capability catalog goes stale.** It is a reviewed table with a guard that every entry names a known provider, plus a config override, plus `Unknown` as the safe default. It is not generated.
- **Screenshots are expensive.** A 1440x900 PNG can cost more tokens than the file it critiques. P002 sets a per-result cap; P006 sets a per-turn budget.
- **The browser is an unobserved egress surface.** Mitigations are the scheme list, the link-local refusal, the per-session profile, the approval split and the audit event. Subresource interception is deliberately out of the first milestone and is recorded as an open question.
- **A managed browser is a large download.** It is opt-in, pinned and digest-verified against a codegg-owned digest.

## 9. Security posture

- Page content is untrusted data, never instruction.
- No credential is reused by default; there is no persistent profile unless the owner decides one.
- `evaluate` is page JavaScript, approval-gated, and cannot start a process.
- `file:` navigation is refused: a screenshot of a local file is an exfiltration path to a model provider.
- Link-local and metadata addresses are refused in every mode.
- The debugging endpoint is loopback, ephemeral and never model-visible.
- Artifacts, not the workspace, hold bytes; the browser writes no repository file.
- A shared checkout refuses the browser through the existing process gate.

## 10. Decisions

All three were answered by the owner (David Bowman) on 2026-12-04: **the defaults recorded here stand.** None is a stop condition, and a later change to any of them is a plan edit rather than a redesign.

- **D1 — media order is image, document, audio, video.** Image unblocks the frontend loop, document is what `read` already returns for a PDF, audio follows, and video stays last because the canonical IR cannot carry a video kind yet. The owner's original framing named image, video and audio; this order is a statement about what each one unblocks, not a ranking of the media.
- **D2 — no authenticated browsing.** A persistent profile that could inherit a signed-in session is not allowed, and every browser profile is per-session and disposable (ADR-0083 decision 9). Allowing one later is a new opt-in with its own decision, because it is identity inheritance rather than a setting.
- **D3 — screenshot budget: one per tool result, four per turn, 1568 px long edge.** The four matches P002's attachment cap and the 1568 px long edge is what keeps a screenshot inside Anthropic's 10 MB base64 limit (5 MB on Bedrock). A project changes them by configuration; the harness enforces them, never the tool.

## 11. Milestone status

| Milestone | Status | Implementation plan | Closure record | Condition |
|---|---|---|---|---|
| P001 model media capability | closed | `plans/implementation/agent-media-and-browser/001-model-media-capability.md` | `plans/closure/agent-media-and-browser/001-status.md` | none |
| P002 tool media attachments | closed | `plans/implementation/agent-media-and-browser/002-tool-media-attachments.md` | `plans/closure/agent-media-and-browser/002-status.md` | none |
| P003 provider media encoding | closed | `plans/implementation/agent-media-and-browser/003-provider-media-encoding.md` | `plans/closure/agent-media-and-browser/003-status.md` | none |
| P004 MCP media passthrough | closed | `plans/implementation/agent-media-and-browser/004-mcp-media-passthrough.md` | `plans/closure/agent-media-and-browser/004-status.md` | none |
| P005 browser surface and egress | conditionally closed | `plans/implementation/agent-media-and-browser/005-browser-surface-and-egress.md` | `plans/closure/agent-media-and-browser/005-status.md` | no provider credential, so no screenshot-to-model description; the launch-time and older-build `[browser]` measurements are unrecorded |
| P006 frontend review loop | conditionally closed | `plans/implementation/agent-media-and-browser/006-frontend-review-loop.md` | `plans/closure/agent-media-and-browser/006-status.md` | the same credential: no screenshot-to-model description and no model-driven iteration |

## 12. Source verification

Verified 2026-12-04 at `809d841f2`: the tool contract and its override count (`src/tool/mod.rs`, `src/tool/backend.rs`), the `read` media branches (`src/tool/read.rs`), the canonical message and encoder types (`crates/codegg-providers/src/provider_core.rs`, `crates/codegg-providers/src/wire.rs`), the MCP result type and both client parsers (`src/mcp/mod.rs`, `src/mcp/local.rs`, `src/mcp/remote.rs`), `ModelInfo` and the discovery comment (`crates/codegg-providers/src/google.rs`), the catalog tables and `STORAGE_LAYOUT_VERSION` (`crates/codegg-core/src/session/schema.rs`, `crates/codegg-core/src/storage/mod.rs`), the tool-result insertion site (`src/agent/loop.rs`), `ProcessKind` and the capability table (`crates/codegg-core/src/process_admission.rs`, `src/tool/process_capability.rs`), the passive browser packages (`docs/playwright.md`), the pinned `eggpool-wire` IR at `9ac6a131`, and the published sources of `chromiumoxide` 0.9.1 and `headless_chrome` 1.0.22. Chrome for Testing asset names and the absent version-root `SHA256SUMS` were read from the last-known-good JSON endpoint and a direct request on 2026-12-04.