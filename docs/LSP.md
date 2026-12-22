# LSP (Language Server Protocol)

CodeGG can connect to language servers for diagnostics, navigation, hover information, completion, formatting, rename, and code actions. The implementation lives in `crates/egglsp/`; `src/lsp/` is a thin re-export shim. See `architecture/lsp.md` for the module contract.

## Install and configure a language server

CodeGG resolves a server command from `PATH` and its LSP cache. The built-in `rust-analyzer` definition includes a download specification. Other language servers must be installed separately or configured with an explicit command.

Add server settings to your CodeGG config. The `lsp` object is keyed directly by server id, and `command` is an array containing the executable and its arguments:

```jsonc
{
  "lsp": {
    "rust-analyzer": {
      "command": ["rust-analyzer"]
    },
    "typescript-language-server": {
      "command": ["typescript-language-server", "--stdio"]
    }
  }
}
```

A server rule can also set `env`, `initialization`, `workspace_configuration`, or `restart`. Set `"disabled": true` on one rule to disable that server. Leaving an id out of the map uses its built-in definition. File types and language IDs are configured separately in `languages.toml`; LSP rules do not have an `extensions` field. Formatter extension settings remain separate.

Common built-in server ids include `rust-analyzer`, `pyright`, `typescript-language-server`, `gopls`, and `clangd`.

## Declare languages and file types

CodeGG reads a separate Helix-format `languages.toml`: the user-level file is `<config_dir>/codegg/languages.toml`, and the nearest project file is `.codegg/languages.toml`. The compiled catalog is the base; global declarations apply before project declarations. An explicitly supplied `file-types` list replaces the earlier list for that language.

A language declaration can select file types, root markers, a wire `language-id`, and a language server by name. Put language-server process settings such as `command`, `args`, `environment`, and `config` in the user-level file; those fields are refused and reported in a project file. The service catalog is built at service construction and is not hot-reloaded. Run `codegg doctor lsp` to see effective language entries, matched file types, sources, and loader problems.

See the [commented `languages.toml` example](languages.toml.example).

## Let the model use LSP

The model-facing `lsp` tool is hidden by default. To expose it, add this setting to your config:

```jsonc
{
  "experimental": {
    "lsp_tool": true
  }
}
```

This setting exposes the tool; it does not install a language server. CodeGG's LSP tool can then use the configured service for navigation, hover, diagnostics, and code actions.

## Editor reads and previews

Editor reads such as hover, navigation, symbols, signature help, formatting preview, and rename preview are warm-only. They do not start a language server. If no server is running for the workspace, `NotReady` means there is no result yet, not that the server found nothing. If more than one server could handle a file and its extension does not select one, `Ambiguous` reports the candidates instead of choosing one silently.

In the native editor, `gy` requests type-definition navigation through the same warm-only read path; a server without `typeDefinitionProvider` returns the typed unsupported result. `space d` remains the active-file diagnostics view. `space D` opens a bounded workspace view from the existing project diagnostics pull and stream, not a second diagnostics request. NotReady or stale data retains the last complete diagnostics set. Workspace diagnostics stay current for a bound local workspace even with no chat session: the daemon publishes them under the workspace's project, and a session-less update carries no session id. A semantic-token refresh is ambient — it never opens or closes an open LSP panel and waits while one is open or a read is in flight. Diagnostic messages and hover text render as plain rows (hover drops markdown fences), and a narrow editor uses a shorter LSP panel key hint so the close key stays visible.

Formatting and rename produce previews. Review the proposed change before applying it. The checked apply path refuses to overwrite unsaved edits or a file that changed after the preview was created. Code actions that include a command are not applied, because CodeGG does not execute LSP commands from that review surface.

## Source verification

Verified 2026-12-21 for the language-catalog guidance against `load_languages_config` in `crates/codegg-config/src/languages.rs`, `configured_service_at_root` in `src/lsp/mod.rs`, `LanguageCatalog` and `resolve_launch_spec` in `crates/egglsp/`, and `build_doctor_report` in `crates/egglsp/src/doctor.rs`; checked the shipped example in `docs/languages.toml.example`.

Verified 2026-11-15 against `crates/egglsp/src/server.rs`, `crates/egglsp/src/config.rs`, `crates/egglsp/src/service.rs`, `crates/egglsp/src/operations/`, `src/lsp/`, `src/tool/lsp.rs`, `src/main.rs`, `crates/codegg-config/src/schema.rs`, and `crates/egglsp/src/mutation.rs`. Confirmed server resolution and download metadata, configuration fields, the default-off `experimental.lsp_tool` exposure gate, warm-only editor reads, preview application checks, and refusal to execute command-bearing code actions.

Verified 2026-12-21 for `gy` and `space D` against `LspReadOperation::TypeDefinition` and `LspDiagnosticsGetRequestDto` in `crates/codegg-protocol/src/lsp.rs`, `type_definition_for_warm_client` in `crates/egglsp/src/operations/navigation.rs`, `CoreDaemon::lsp_read_get` and the existing diagnostics route in `src/core/daemon_lsp.rs`, and the TUI editor gesture/state implementation.

Verified 2026-12-22 for session-less workspace diagnostics, ambient semantic refresh and plain-row rendering against `workspace_diagnostics_target` and `publish_changed_diagnostics` in `src/core/daemon_lsp.rs`, `request_editor_semantic_tokens` and `read_opens_panel` in `crates/codegg-tui/src/commands/editor.rs`, and `apply_semantic_read`, `single_line_diagnostic_message`, `hover_lines` and `EditorWidget::lsp_panel_title` in `crates/codegg-tui/src/`.
