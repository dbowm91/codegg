# ADR-0082 — Media is a capability-gated tool outcome

Status: **accepted** — owner decision 2026-12-04. Acceptance authorizes the direction; it does not implement P001–P004.

Date: 2026-12-04

Decision owners: David Bowman (owner). The requirement is owner-stated, 2026-12-04: "we do need to build out modality for codegg to match current realities, models support more than text. image, video, audio etc. we should get model capability where available and handle this appropriately, as this is the first step for adding support for frontend development."

Related specification sections:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md` §4.2 (Explicit ownership)

Affected subsystem roadmap:

- `plans/subsystems/agent-media-and-browser-roadmap.md` — milestones P001 (capability), P002 (tool media outcomes), P003 (provider encoding) and P004 (MCP passthrough).

Related ADRs:

- ADR-0050 — per-model reasoning capability is resolved from an authoritative record rather than a caller's guess. This decision extends the same shape to media instead of introducing a second mechanism.
- ADR-0054 — the daemon owns the provider-visible history. A media message appended by the harness is part of that history, not a frontend decoration.
- ADR-0053 — the projection is the daemon's published read model. A media part is a projection addition, so the TUI and the desktop read the same fact.
- ADR-0001 — programmatic tool execution authority: the daemon and scheduler remain the sole authority for durable and heavy work, and a tool program is not a second scheduler. Media rides an ordinary broker result and adds no third execution path.

## Context

CodeGG can already encode an image for a provider, and cannot produce one. The asymmetric state was measured at `809d841f2`:

1. **The tool contract is text.** `src/tool/mod.rs` declares `async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError>`. A tool that reads an image returns the literal string `[image/png base64 attachment]` followed by base64 (`src/tool/read.rs`). The same function base64-encodes a PDF under `application/pdf`. Neither is an image or a document to a model; both are tokens.
2. **The provider path already carries images.** `crates/codegg-providers/src/wire.rs` maps `ContentPart::Image` to a canonical image block with a `MediaSource`, and `Message::User { content: Vec<ContentPart> }` exists on the canonical message type. The gap is that only user attachments construct it (`src/core/daemon_commands.rs`, `crates/codegg-tui/src/app/mod.rs`).
3. **MCP media is discarded.** `McpClient::call_tool_structured_with_meta` (`src/mcp/local.rs`) collects only `content[type = "text"]` plus `structuredContent` and `content[type = "json"]`. An `image` or `audio` block is ignored. A result whose only block is an image becomes an **empty string**, not an error — a silent loss.
4. **Capability is a single conflation-prone boolean.** `ModelInfo` carries `supports_vision: bool` (`crates/codegg-providers/src/provider_core.rs`), persisted as `provider_connection_models.supports_vision` (`crates/codegg-core/src/session/schema.rs`). The Gemini discovery path sets it to `false` and says why: capability booleans "are not advertised at all and stay false, meaning unknown, never in capable" (`crates/codegg-providers/src/google.rs`). One bit therefore carries three distinct states and cannot express audio, video or documents.
5. **The canonical IR is wider than CodeGG's projection.** At the pinned `eggpool-wire` revision `9ac6a1318e8db3c034b5ab54987317752d5ffea6`, `CanonicalBlockKind` has `Text`, `Image`, `Document`, `Audio`, `Reasoning`, `ToolCall`, `ToolResult` and `Refusal`; `MediaSource` carries `media_type`, `data`, `uri`, `detail` and `file_id`. There is no `Video` variant. CodeGG's own `ContentPart` has only `Text` and `Image`.
6. **Providers bound media hard.** Anthropic accepts at most 10 MB base64 per image (5 MB on Bedrock), and rejects an oversized `tool_result` image rather than downscaling it; Gemini bounds a whole inline request to 20 MB. A harness that forwards a screenshot unscaled produces an API error, not a rendered page.

The owner's requirement is capability-driven rather than provider-specific: resolve what the selected model can accept, send what it can, and tell the truth about what was withheld.

## Decision

1. **Capability is a four-axis record.** `MediaCapabilities` has `image`, `audio`, `video` and `document` axes. Each axis is `Supported`, `Unsupported` or `Unknown`. `Unknown` is never treated as supported.

2. **Capability is resolved once per turn.** The input is the selected `(provider, model)` plus the session's config override. The result travels on the request context and is consulted by the agent loop and by each encoder; no encoder queries discovery mid-encode.

3. **Precedence is fixed and explicit.** An explicit configuration override wins; then the reviewed catalog; then provider discovery, where the provider advertises the fact; then `Unknown`. Capability is not inferred from a model id at request time.

4. **Media is a tool outcome, not a tool string.** A tool may return attachments alongside its text. `StructuredToolResult` gains `attachments`; the text remains the complete human- and text-model-readable account of what happened. `execute_structured` is already the rich path — 46 override sites in `src/` at this baseline — so adding a field extends a contract those overrides already build.

5. **The wire shape is a user-role media message.** For each attachment the harness appends one `Message::User` containing a caption and the media, **after** the tool message. The tool message stays text. This is the portable shape: an OpenAI-compatible tool message is text-only, while Anthropic and Gemini accept media in the following user turn. Media is never smuggled into a tool-result string.

6. **Attachments are bounded before they are sent.** Per result: at most four attachments by default. Per attachment: a byte cap, a long-edge pixel cap, and one artifact handle. An image that exceeds the cap is downscaled locally, and the caption says so. A provider never receives a payload the capability record or the provider's own documented limit cannot accept.

7. **Withholding is a visible fact.** When the resolved capability is `Unsupported` or `Unknown`, the harness emits a text notice naming the kind and the handle (`media_dropped_by_capability`) instead of silently omitting it. The text account in decision 4 still describes what the tool produced.

8. **MCP media is the same attachment type.** `McpToolCallResult` gains attachments parsed from `image` and `audio` blocks and from blob resources; the MCP adapter converts them to `StructuredToolResult.attachments`. There is no second media path, and an image-only result is no longer an empty string.

9. **Video is carried as a document until the IR grows a video kind.** The projection preserves the media type. When `eggpool-wire` adds a `Video` variant, the change is a mapping change, not a stored-data migration.

10. **The artifact store is the one home for bytes.** Media is stored as a session artifact (`ArtifactKind::Image` exists; audio, video and document are added) and referenced by handle. The repository working tree is never the store. The projection carries a media part so a frontend can render the same bytes the model received.

11. **Text-only models keep a complete path.** Every media-producing tool documents its text account, and every milestone that adds a media kind adds the text fallback in the same work package. A tool whose only output is an image is not acceptable.

## Consequences

Positive: one capability mechanism serves every provider; a screenshot becomes an image rather than 200 KB of base64; MCP servers that return images stop silently returning nothing; the `read` tool stops inflating context with encoded bytes; the frontend can render what the model saw.

Negative: a reviewed capability catalog is a maintenance surface and will lag new models. This is accepted because the alternative — guessing — fails at the provider, mid-turn, after tokens are spent. The catalog is a table with a test that every entry names a known provider family, not a generated asset.

Negative: appending a user message after a tool result changes the transcript shape. Sessions that already contain base64 text keep it; nothing rewrites history.

Neutral: audio and video support is capability-gated per provider and will be absent on most OpenAI-compatible endpoints. That absence is reported, not hidden.

## Alternatives considered

- **Keep base64 text and teach prompts to interpret it.** Rejected: a model cannot see base64, and the token cost is unbounded in a way no projection budget can express.
- **Add an attachment return type to `Tool::execute`.** Rejected: it changes every implementation and every test double for no gain, when `execute_structured` already returns a struct with room for it.
- **Put the image inside the tool result block.** Rejected: only some providers accept it, Anthropic rejects an oversized one fatally, and the OpenAI-compatible grammar has no such shape.
- **Resolve capability by model-name prefix at request time.** Rejected: it is a guess dressed as a record, it cannot be overridden by an operator, and it fails silently for new models.

## Supersession

None. This decision does not supersede ADR-0050: reasoning capability and media capability remain separate records with separate failure modes, resolved by the same precedence rule.

## Source verification

Verified 2026-12-04 against the worktree at `809d841f2`: `Tool` and `execute_structured` (`src/tool/mod.rs`), `StructuredToolResult` (`src/tool/backend.rs`), the image and PDF branches of `read` (`src/tool/read.rs`), `ToolOutputProjection` (`src/context/projection.rs`), the tool-result insertion site and its `Message::Tool` push (`src/agent/loop.rs`), `Message` and `ContentPart` (`crates/codegg-providers/src/provider_core.rs`), the canonical image encoder (`crates/codegg-providers/src/wire.rs`), `McpToolCallResult` and `call_tool_structured_with_meta` (`src/mcp/mod.rs`, `src/mcp/local.rs`), `ModelInfo` and `supports_vision` (`crates/codegg-providers/src/provider_core.rs`, `crates/codegg-providers/src/google.rs`), the model catalog columns and `STORAGE_LAYOUT_VERSION = 100` (`crates/codegg-core/src/session/schema.rs`, `crates/codegg-core/src/storage/mod.rs`), and the pinned `eggpool-wire` IR at `9ac6a1318e8db3c034b5ab54987317752d5ffea6`. Provider limits read from the Anthropic vision documentation (10 MB per image on the API, 5 MB on Bedrock, oversized `tool_result` images rejected) and the Gemini image-understanding documentation (20 MB inline request total).