# Tools

Tools are the operations available to the agent. Native tools, configured MCP servers, and installed plugins use CodeGG's permission and safety controls. See [docs/security-semantics.md](security-semantics.md) for command classification and escalation behavior.

## Permissions and workspace scope

The `tools` config map enables or disables individual tools. The `permission` map sets a per-tool action, such as `allow`, `ask`, or `deny`. Agent permissions can narrow the tools available to that agent. A hard deny cannot be overridden by an approval prompt. Omitted settings use the active configuration and agent policy.

A skill's `allowed-tools` field is descriptive metadata. It does not grant tool permission.

File tools resolve relative paths from the session workspace. The `session_working_directory` tool can set a default subdirectory for later work, but it does not change the workspace security boundary. If CodeGG has no workspace root, workspace tools refuse instead of using the process's current directory.

Workspace-rooted execution is target-scoped: local targets resolve to local filesystem paths, while a remote root is validated text and cannot be converted to a local `Path` or `PathBuf`. On a registered remote workspace, forwarded tools run on the remote CodeGG node through the coordinator's proxy registry, while coordinator-only tools (such as todo, memory and web research surfaces) stay local. Per-target tools (Git and LSP until R006) and must-refuse tools (for example `terminal`, `test` and `python_script`) are refused with a typed error instead of running locally. Every forwarded call still passes the same coordinator permission, approval and contract checks as a local call; model selection, audit and session storage remain local. A dropped node connection reconnects and resumes the same invocation instead of running it twice. Remote managed worktrees and branches are not supported yet; sessions start at the remote root.

## Tool families

| Family | Tools | Purpose |
|---|---|---|
| Filesystem | `read`, `write`, `edit`, `apply_patch`, `replace`, `diff`, `glob`, `grep`, `list` | Inspecting and changing workspace files |
| Shell and execution | `bash`, `terminal`, `test`, `batch`, `python_script`, `verify` | Shell commands, tests, scripts, and bounded project checks. Interactive PTYs are a TUI surface. |
| Browser | `browser`, `browser_act` | Open and inspect a session-owned page, capture screenshots, read bounded console and network evidence, measure layout (`layout`), and audit every configured viewport in one call (`audit`). The overflow verdict is computed by CodeGG, not by the model. See [Browser](browser.md); live launch requires a verified pin that is not populated. |
| Programs and discovery | `tool_program`, `tool_search`, `question`, `skill`, `skill_proposal`, `image`, `context_read`, `invalid` | Reusable read-only tool sequences, discovery, questions, skills, image and context reads |
| Source intelligence | `lsp`, `lsp_read`, `lsp_preview_apply`, `codesearch`, `repo_map`, `ci_watch` | Code navigation, diagnostics, previews, and repository inspection |
| Version control | `git`, `git_query`, `git_read`, `commit` | Repository facts, changes, and commits |
| Research and evidence | `research`, `research_search`, `repo_search`, `repo_fetch`, `security_search`, `batch_fetch`, `evidence_bundle`, `websearch`, `webfetch` | Local and external evidence lookup |
| Planning and tasks | `task`, `job`, `todoread`, `todowrite`, `plan_enter`, `plan_exit`, `goal_get`, `goal_request_completion`, `goal_update_progress`, `work_order`, `work_plan_get`, `work_plan_update_item`, `session_working_directory` | Delegation, plans, goals, and progress |
| Review and validation | `review`, `security`, `text_equal`, `text_diff_explain`, `text_replace_check`, `text_inspect`, `text_fingerprint`, `text_security_inspect`, `validate_json`, `validate_toml`, `path_normalize`, `identifier_inspect`, `structured_data_compare`, `command_preflight`, `config_preflight`, `math_eval`, `unit_convert` | Reviews and deterministic checks |
| Extensions and resources | `mcp_resource_read`, `mcp_resource_search`, `extension_search`, `extension_install_request`, `memory_get`, `memory_search` | MCP resources, extensions, and memory |

The list can vary with enabled tools, provider and server configuration, and the active session. Use `tool_search` to discover available tools, or run `codegg doctor` for subsystem status.

## Choosing a tool

- Use structured file tools for workspace paths. Use `bash` when you need shell syntax.
- Use `git_query` for bounded repository facts. Use `git` or `commit` for supported mutations.
- Use `lsp` and `lsp_read` for language-server information. LSP exposure is controlled by `experimental.lsp_tool`; see [docs/LSP.md](LSP.md).
- Use `repo_search`, `repo_fetch`, and `repo_map` for repository search. CodeGG uses the Eggsearch sidecar for search; check `codegg doctor search` if it is unavailable.
- Use configured MCP servers and installed plugins for their contributed tools. See [docs/MCP.md](MCP.md) and [docs/PLUGINS.md](PLUGINS.md).

## Tool discovery and deferred tools

`tool_search` searches native tools and tools exposed by configured MCP servers,
subject to the same permission, exposure, and disabled-tool filters. Broad
queries return compact descriptors; an exact `name` with `detail: "schema"`
returns that tool's input schema. On providers that do not support deferred tool
loading, a deferred tool is omitted from provider requests until its exact
schema is looked up, which activates it for later requests in the same session.
Activation is in-memory only: it is dropped when the tool is no longer allowed
and requires a fresh lookup if it becomes allowed again, and a new session or
restart starts with no activated tools. Set `tool_deferral.defer_loading = false`
to send all authorized tools immediately without unsupported deferral flags. See
[MCP](MCP.md) for MCP server exposure and transport configuration.

## Read paging and truncation

`read` pages text by 1-indexed `offset` and line-count `limit` (default 300).
Large inline text responses use a head-and-tail cut around the 7500-byte budget,
so middle content can be omitted. Follow an emitted line offset to continue;
cut-specific hints may set `limit=1` to retrieve the next reachable line. If an
over-budget line has omitted interior bytes, line paging cannot expose them; use
a byte-oriented reader instead. If a later omitted line is reachable, `read` can
still emit one offset to that line while stating that the over-budget line's
interior remains unavailable.

## Image and PDF reads

The `read` tool returns supported image and PDF files as typed attachments
alongside a concise text summary; it does not place base64 payloads in tool
text. Whether an attachment is sent to the model depends on the request’s
resolved media capability. Unknown or unsupported media is withheld and
reported in a text notice.

## MCP resource media

`mcp_resource_read` returns a bounded text resource as text. A supported
image, audio, or PDF blob is returned as a typed attachment plus one entry
naming its MIME type and byte length; the blob bytes are not written into the
tool text. Other blob types are reported as metadata only. Malformed or
over-limit media is omitted with a short warning. Whether an attachment
reaches the model follows the same resolved media capability rule as the
`read` tool.

## Process tools

The `test` tool and other managed process work use the daemon's scheduler. Under `--standalone`, tools that require daemon scheduling refuse rather than starting unsupervised work. A required filesystem sandbox that cannot be enforced also refuses before the process starts.

## Shell, plan mode and timeouts

`bash` runs commands under POSIX `sh -c` on Unix, not bash; Windows uses the
configured shell. Plan mode allows read-only `git_query` while mutating tools
remain blocked. A timed-out command keeps its captured output tail and labels the
result with `timed_out`, `stdout_truncated` and `stderr_truncated`.

## Source verification

2026-12-24 — checked EFF004 tool discovery and activation against
`src/tool/tool_search.rs::{ToolSearchTool,ToolSearchSession,activate_exact}`,
`src/agent/request_preparation.rs::{build_tool_definitions,refresh_tool_definitions_for_request,immediate_mandates}`,
and `crates/codegg-config/src/schema.rs::ToolDeferralConfig`.

2026-12-24 — checked `src/tool/read.rs::ReadTool::parameters` and
`ReadTool::execute`, `INLINE_BYTE_BUDGET`, `continuation_after_byte_cut`, and
`line_page_is_reachable` for the line-only schema, bounded byte-cut notice, and
reachable continuation behavior.

2026-12-17 — checked `src/tool/bash.rs::BashTool::description` (POSIX `sh` on Unix),
`src/tool/disclosure.rs::PLAN_ALLOWED` (`git_query`), and
`src/tool/bash/process.rs::partial_timeout_report` (`timed_out`,
`stdout_truncated`, `stderr_truncated`).

Verified 2026-12-04 against `ReadTool::execute_structured` and
`read_png_and_pdf_return_typed_attachments_without_base64_text` in
`src/tool/read.rs`; `ToolAttachment` and `StructuredToolResult` in
`src/tool/backend.rs`; and `prepare_tool_attachments` in `src/agent/media.rs`.

Verified 2026-12-04 for the Browser family against `BrowserTool`, `BrowserActTool`,
`get_session`, `EgressPolicy::check`, `PINNED_SHELL`, and the new `docs/browser.md`.

Verified 2026-12-04 for browser review against `BrowserTool::review`,
`ReviewSettings::resolve`, `MEASURE_EXPRESSION`, and `BrowserReviewConfig`.

Checked 2026-11-23 against `crates/codegg-core/src/command_catalog.rs`, the tool implementations under `src/tool/`, `crates/codegg-tui/src/command.rs`, `crates/codegg-config/src/schema.rs`, and the LSP gate in the config schema.

Verified 2026-12-04 for MCP resource media against
`src/tool/mcp_resource.rs::McpResourceReadTool::execute_result`,
`src/mcp/protocol.rs::parse_resource_contents`, and
`src/agent/media.rs::prepare_tool_attachments`.

2026-12-17 — checked `src/tool/bash/policy.rs::outside_workspace_warning` and
`src/tool/session_working_directory.rs`: the path guard skips known interpreter
paths and quoted literal text (warnings stay advisory), and a working-directory set
reports `applies_to: later_turns` with the same-turn limitation.

2026-12-20 — checked R005 remote tool behavior against
`src/tool/remote.rs::{RemoteToolClass,RemoteProxyTool,RemoteRefusalTool}`,
`src/tool/mod.rs::ToolRegistry::into_remote_registry`, and
`src/core/remote_hosts.rs::SupervisorAttachmentReconnector`.
