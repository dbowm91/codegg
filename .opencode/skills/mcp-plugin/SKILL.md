---
name: mcp-plugin
description: MCP client connections and WASM/process plugin runtime in codegg
version: 1.0.0
tags:
  - mcp
  - plugin
  - integrations
---

# MCP and Plugin Guide

Operational guide for changing `src/mcp/` and `src/plugin/`. The full
contracts live in `architecture/mcp.md` and `architecture/plugin.md`;
this skill covers the lifecycle and security boundaries that are easy
to violate.

## Ownership Map

| Layer | Location | Role |
|-------|----------|------|
| MCP service | `src/mcp/mod.rs`, `local.rs`, `remote.rs` | `McpService`, `McpTool`, `McpClientType`, `McpExposurePolicy`; stdio child vs HTTP+SSE remotes; `McpConnectionManager` |
| MCP auth/CLI | `src/mcp/auth.rs`, `cli.rs`, `ide_server.rs` | `OAuthManager` (PKCE, token encryption, callback server), `add/list/remove/enable/debug`, `openDiff` IDE server |
| Eggsearch wiring | `src/search_backend/`, `src/mcp/` bootstrap | Production search wrappers dispatch via `search_backend` → eggsearch MCP; CodeGG has no in-tree external-search provider implementation. New web-search providers belong in external `eggsearch`. |
| Plugin service | `src/plugin/service.rs`, `registry.rs`, `manifest.rs` | `PluginService` hook dispatch + command invocation; `PluginRegistry` capability index; `PluginManifest`/`PluginCapability`/`PluginRuntimeSpec` |
| Plugin runtimes | `src/plugin/runtime/process.rs`, `runtime/wasm.rs`, `runtime/wasm_cache.rs`, `runtime/builtin.rs`, `src/plugin/loader.rs`, `src/plugin/builtin/` | Process commands, sandboxed WASM (`plugins` feature; `WasmModuleCache` mtime-keyed), `BuiltinRuntime`/`BuiltinHandlerRegistry`, native auth hook handlers (copilot, gitlab, codex, poe) |
| Plugin policy | `src/plugin/policy.rs`, `permission.rs`, `lifecycle.rs`, `activation.rs` | Composite `PluginPolicy`, `check_*_allowed`, typed lifecycle I/O, durable global/workspace activation |
| Plugin UX | `src/plugin/management.rs`, `management_ui.rs`, `marketplace.rs`, `install.rs`, `hooks.rs`, `event_bus.rs`, `api.rs` | Manager/doctor views, marketplace, path-validated install/uninstall, hook types, `PluginEventBus`, `API_VERSION` |

## Hard Rules

1. **New web-search providers belong in `eggsearch`.** CodeGG has no
   in-tree external-search provider path. Search dispatch is Eggsearch or
   disabled; provider failures never trigger a second provider stack.
2. **WASM needs the `plugins` feature.** Process and built-in paths are
   always available; never gate them behind the feature flag.
3. **Install paths are validated.** `install_from_path`/`uninstall` enforce
   containment; skill-style `allowed-tools`-equivalent metadata never
   grants permissions.
4. **MCP OAuth is server-scoped lifecycle, not a single secret.** Reuses
   only the canonical master key + crypto from provider-auth; retains a
   decrypt-only `CODEGG_ENC_v1` reader (`src/mcp/auth.rs`).
5. **Plugin UI goes through `UiNode`/`UiEffect`.** Management renderers in
   `management_ui.rs` stay within `crates/codegg-protocol` wire limits.
6. **The MCP config key is the server name.** `Config.mcp` is
   `Option<HashMap<String, McpEntry>>`
   (`crates/codegg-config/src/schema.rs`), so the TOML is
   `[mcp.<name>]` / JSON `"mcp": { "<name>": {...} }`. There is no
   `mcp.servers` level — nesting one registers a phantom all-`None` entry
   named `servers` instead of the intended servers, and does not fail
   loudly.
7. **The plugin manifest filename is `manifest.toml`.** `src/plugin/loader.rs` (`load_manifest`)
   joins `plugin_dir.join("manifest.toml")`; there is no `plugin.toml`
   discovery fallback. Every example under `examples/plugins/` ships
   `manifest.toml`.
8. **Host-scoped Eggsearch is private managed-child metadata.** Only the
   CodeGG-managed stdio Eggsearch connection receives the host scope token and
   per-call workspace root in MCP request metadata. Keep the token private to
   that connection, keep scope out of public tool schemas and arguments, and
   send an explicit null root when accepted workspace authority is unavailable.
   Eggsearch validates the token and isolates local retrieval state per root;
   an explicit local-required request must fail closed when that root is absent
   or has no matching repository. Standalone Eggsearch configuration and
   explicit remote MCP connections retain their unscoped behavior.
9. **MCP tools enter discovery as a bounded view, never as catalog entries.**
   `AgentLoop::build_tool_definitions` merges
   `McpService::list_filtered_tools` with native definitions before
   `apply_tool_exposure_filter` and
   `ResolvedToolSurface::resolve_with_categories`; `discovery_metadata_for_surface`
   bounds descriptions/schemas and uses the conservative external category and
   actual deferral state. `ToolSearchTool`/`ToolSearchSession`
   (`src/tool/tool_search.rs`) serve native and policy-allowed MCP tools, and
   only exact `name` + `detail=schema` queues a session-local activation applied
   on the next request. `ToolBroker`, permission, and `McpExposurePolicy`
   authority are unchanged. See `architecture/agent-tool-surface.md`.

## Testing

```bash
cargo test -p codegg mcp::
cargo test -p codegg plugin::
cargo test --test config_provider -- mcp            # MCP client integration tests
cargo test --test config_provider -- mcp_reconnect  # reconnect path
cargo test --test config_provider -- fake_eggsearch_mcp
PYTHONPATH=examples/plugins/sdk-python \
  python3 -m unittest discover examples/plugins/sdk-python/tests   # separate SDK
cargo test -p codegg --features plugins  # WASM-gated paths (via verify full)
./scripts/validate_plugin_ui.sh
```

The root package's integration tests are **families** — one cargo executable
per subject area, under `tests/<family>/`. `cargo test --test <member>` names
no target, selects zero tests, and still exits 0. The three MCP members live
in the `config_provider` family, so the correct form is
`cargo test --test config_provider -- <member>`.

Docs: `docs/MCP.md` and `docs/PLUGINS.md` are user integration notes;
`architecture/` is authoritative.

## See Also

- `architecture/mcp.md`, `architecture/plugin.md`, `architecture/search_backend.md`
- `.opencode/skills/provider-auth/SKILL.md` — credential store vs MCP TokenSet
- `.opencode/skills/agent/SKILL.md` — MCP/tool batch boundary in the loop

## Source verification

Verified 2026-12-24 against `src/mcp/mod.rs::{McpExposurePolicy,McpService::list_filtered_tools}`, `src/mcp/protocol.rs::bounded_schema`, `src/tool/tool_search.rs::{ToolSearchTool,ToolSearchSession}`, and `src/agent/request_preparation.rs::{build_tool_definitions,discovery_metadata_for_surface}`.
