# Agent media milestone P004 — MCP media passthrough

Status: implemented — closed; closure record `plans/closure/agent-media-and-browser/004-status.md`.
Repository baseline: `809d841f2`

Source roadmap: `plans/subsystems/agent-media-and-browser-roadmap.md` §7 P004
Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`

Applicable ADRs:

- ADR-0082 — decision 8 is this milestone: MCP media becomes the same attachment type, and an image-only result stops being an empty string.
- ADR-0001 — the MCP call is a broker tool call like any other; media does not create a second execution path.
- ADR-0057 — the daemon owns the plugin and MCP catalogue. This milestone changes neither the catalogue nor the connection lifecycle.

Primary class: infrastructure

Depends on: P002 (the attachment type).

## 1. Objective

Stop discarding MCP media. A server that returns an `image` or `audio` content block, or a blob resource with a media type, produces an attachment the model can see, through the same pipeline every other tool uses.

The milestone also closes a silent defect: today an MCP result whose only content is an image produces an **empty** tool result, because the parser collects text and structured content only and finds neither.

## 2. Why this milestone is ready

- The service seam is one function, `McpService::call_tool_structured`, and both clients implement the same return type (`src/mcp/mod.rs`, `src/mcp/local.rs`, `src/mcp/remote.rs`).
- P002 gives the destination: `StructuredToolResult.attachments` and the harness that gates and appends it.
- The MCP specification's content block set is fixed and known: `TextContent`, `ImageContent`, `AudioContent`, `EmbeddedResource` and `ResourceLink`.
- The repository already bounds MCP payloads by constants (`MAX_RESOURCE_TEXT_BYTES` and its siblings), so the pattern for a byte cap exists.

## 3. Current implementation evidence

- `McpToolCallResult { text, structured, is_error, result_type, metadata }` (`src/mcp/mod.rs`).
- `call_tool_structured_with_meta` filters `content` to `type == "text"`, joins those, and falls back to `structuredContent` or `content[type = "json"]`; anything else is ignored (`src/mcp/local.rs`).
- `McpRemoteClient::call_tool_structured` delegates to the same shape (`src/mcp/remote.rs`), and `McpService::call_tool_structured` is the caller-facing seam (`src/mcp/mod.rs`).
- `if content.is_empty() && structured.is_none()` is the only invalid-result check, so a one-image result passes validation and yields an empty string.
- Resource reads carry `mime_type`, `text` and `blob` (`src/mcp/mod.rs`) and bound the blob at `MAX_RESOURCE_TEXT_BYTES`.

## 4. Invariants that must not regress

1. **One parser.** Local and remote clients share the content parser; a second implementation is the defect this milestone exists to prevent.
2. **Text ordering is preserved.** Text parts keep their order and are joined exactly as today.
3. **Media never becomes text.** An image block is not base64-encoded into the result string.
4. **A bad block is a warning, not a failure.** Oversized or undecodable media is dropped with a bounded warning in the text; the tool call still succeeds.
5. **Caps are the harness's, not the server's.** The parser bounds before the attachment is built.
6. **An image-only result is valid.** It yields an attachment, an empty text, and `is_error = false`.
7. **Resource reads keep their shape.** A text resource is unchanged; a media blob gains an attachment.

## 5. Scope

In:

- `McpAttachment` and `McpToolCallResult.attachments`;
- one shared content parser in `src/mcp/protocol.rs`;
- both clients and the service return type;
- the adapter to `StructuredToolResult.attachments`;
- the media branch of a resource read;
- caps and warnings.

Out:

- MCP server installation, transport or auth;
- `resource_link` fetching;
- prompts and sampling;
- any change to tool discovery or schemas;
- the browser (P005).

## 6. Required production changes

- `src/mcp/mod.rs`: `pub struct McpAttachment { pub media_type: String, pub bytes: Vec<u8>, pub name: Option<String> }`; `McpToolCallResult.attachments: Vec<McpAttachment>`; constants `MAX_MCP_MEDIA_BYTES` and `MAX_MCP_MEDIA_COUNT`.
- `src/mcp/protocol.rs`: `fn parse_content(content, caps) -> ParsedContent { text, structured, attachments, warnings }` — the single parser; base64 decoding is bounded and a decode error becomes a warning.
- `src/mcp/local.rs` and `src/mcp/remote.rs`: replace their inline collection with the shared parser.
- The adapter that builds a tool result from `McpToolCallResult` maps attachments to `ToolAttachment` and appends warnings to the text.
- `mcp_resource_read`: a blob whose mime type is `image/*`, `audio/*` or `application/pdf` becomes an attachment; text blobs are unchanged.

## 7. Ordered work packages

### A. The parser

Intent: one function, tested without a server.

Changes: `parse_content` and its caps.

Acceptance: a table test for text-only, text-plus-image, image-only, two images, audio, an oversized block, invalid base64 and an unknown block type.

### B. Both clients

Intent: neither client can drift.

Changes: the two call sites.

Acceptance: a test that a local and a remote fixture with the same content produce the same `McpToolCallResult`.

### C. The adapter and the empty-result fix

Intent: the defect is pinned by a test that fails before the change.

Changes: the tool-result mapping.

Acceptance: a test that an image-only MCP result yields one attachment, an empty text and success; the same fixture on the baseline yields an empty string, and the closure record quotes both.

### D. Resources

Intent: a media blob read is not a base64 dump.

Changes: `mcp_resource_read`.

Acceptance: a test that a `image/png` blob yields an attachment and a text line naming the mime and the size.

## 8. Failure, cancellation, restart and contention semantics

- A server that streams a partial block is bounded by the transport's existing message cap; the parser never sees an unbounded buffer.
- A decode failure drops that one attachment and adds one warning; other blocks in the same result are unaffected.
- The result is not retried on a dropped attachment: the call succeeded, and a retry could duplicate side effects.
- No state survives the call; nothing is cached.

## 9. Compatibility and migration

- No protocol, config or database change.
- `McpToolCallResult` gains a field; every construction site is inside `src/` and is updated in the same change.
- Text output for existing servers is byte-identical, which the existing MCP tests pin.
- A server that returns only an image changes from an empty result to an attachment. That is the intended fix and is recorded as a behaviour change.

## 10. Required tests

- the parser table from §7 A;
- the local and remote equivalence test;
- the image-only regression test;
- the resource blob test;
- the existing MCP tests unchanged, except any that asserts the empty-string behaviour, which is rewritten with both expectations quoted.

## 11. Required verification commands

    cargo test --lib mcp::protocol
    cargo test --lib mcp
    cargo test --test mcp_transport
    scripts/verify.sh quick
    scripts/verify.sh scoped

If the transport family has a different name in `docs/test-ownership.toml`, use that name and record the substitution. Report each command's actual result; a command not run is reported as not run.

## 12. Documentation updates

- `architecture/mcp.md` — the content parser, the attachment type, the caps and the warning rule.
- `docs/MCP.md` — that image and audio results are visible to a vision-capable model, and what happens when they are not.
- `docs/tools.md` — `mcp_resource_read`'s media behaviour.

## 13. Acceptance criteria

1. An image-only MCP result yields one attachment, no text and success.
2. A text-plus-image result keeps the text verbatim and adds the image.
3. An audio block yields an audio attachment when the model supports audio, and a withheld notice when it does not.
4. A block over the byte cap is dropped with one warning naming the size; the call still succeeds.
5. Invalid base64 is a warning, not an error.
6. Local and remote clients produce identical results for the same content.
7. A media blob resource yields an attachment and a bounded text line.

## 14. Stop conditions

- the parser cannot be shared because the two clients receive different JSON shapes — stop and name the difference;
- the transport cap is below the media cap, making the media cap unreachable — record both and set the media cap under the transport cap;
- the adapter cannot reach `StructuredToolResult` without a second conversion — stop and name the seam.

## 15. Closure evidence required

- the test names and results for §10, with the exact commands from §11;
- the before-and-after of the image-only result;
- one real server result, with the server named, if a server is available; otherwise state that none was exercised;
- a closure record at `plans/closure/agent-media-and-browser/004-status.md` listing every criterion above as met or not met.

## 16. Handoff notes

- The empty-string behaviour is the defect. Write the failing test first; it is the milestone's receipt.
- Do not add a second parser in `remote.rs`. If the JSON differs, branch inside one function.
- Warnings go in the text the model reads, bounded, and never contain the payload.
- `resource_link` is a pointer, not content. Do not fetch it here.
