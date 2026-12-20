# ADR-0106: Unified Focus-Scoped Helix-Format Keymap and VIM Profile

Status: accepted

Date: 2026-12-20

Decision owners: project maintainers

Related specification sections:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`

Affected subsystem roadmaps:

- `plans/subsystems/tui-keymap-and-vim-parity-roadmap.md`
- `plans/subsystems/tui-editor-helix-keymap-config-roadmap.md`

## Context

The TUI has three keymap mechanisms that do not share a resolver: the static
`DEFAULT_BINDINGS`/`VIM_BINDINGS` maps and `codegg.jsonc` `keybinds` overrides in
`crates/codegg-tui/src/input.rs`; the Helix-shaped `editor.toml` parser in
`crates/codegg-config/src/editor.rs` whose only wired surface is the editor Normal-mode
space menu; and per-dialog/component key handlers that do not consult a config at all.
`vim_mode` already switches the TUI binding map and help, but the editor buffer still
implements only Helix motions.

Workorder 6 requires one Helix-style nested TOML configuration spanning TUI, desktop and
editor surfaces, resolved by focus and mode (global, editor, composer, panel) with stable
action names, conflict diagnostics, generated help, backward-compatible legacy overrides,
and a first-class VIM motion layer switchable globally and persisted.

## Decision drivers

1. One config grammar must serve multiple frontends without the config crate depending on
   TUI internals, and without changing focused terminal keystrokes.
2. Existing user overrides (`editor.toml` `[keys.normal...]`, `codegg.jsonc` `keybinds`) must
   keep working while canonical focus-scoped tables take precedence.
3. Helix and VIM must be separate motion implementations selected by one global profile, so
   VIM work cannot regress Helix semantics.
4. Help must describe the active bindings, not a hand-maintained table beside them.
5. Switching profiles must be immediate and durable without any new daemon RPC.

## Considered options

### Option A — Extend the existing flat `keybinds` map with prefixes

Benefits: smallest code change. Costs: not Helix's nested format, cannot express multi-key
sequences or scopes cleanly, and leaves `editor.toml` as a second competing format.
Rejected.

### Option B — A second TOML file for TUI bindings beside `editor.toml`

Benefits: no parser changes. Costs: contradicts the single-config requirement and splits
conflict detection and help across two sources. Rejected.

### Option C — One focus-scoped Helix-format `editor.toml` compiled by one resolver (selected)

`editor.toml` becomes the single keymap configuration for every surface. Tables nest under
`[keys.<focus>.<mode>.<key-sequence...>]`, preserving Helix's nested key grammar and the
existing `[keys.normal...]` spelling as a legacy editor-normal alias. `codegg.jsonc`
`keybinds` remains a legacy overlay until migration is complete. A shared parser/flattening
model in `codegg-config` feeds a frontend action-catalog resolver in the TUI, whose grouped
action keys feed help, diagnostics and the desktop foundation.

## Decision

**D1 — Format and scopes.** `editor.toml` (global `<config dir>/codegg/editor.toml` then
project `.codegg/editor.toml`) is the single canonical keymap file. Its `[keys]` table accepts
focus-scoped tables for `global`, `editor`, `composer` and `panel`; each focus holds mode
tables (`normal`, `insert`, and `select` for the editor) whose entries are Helix-style nested
key tables: a string value is a stable action name, a nested table is a multi-key prefix.
Legacy mode-first `[keys.normal...]` tables (and `insert`/`select`) are parsed as editor
mode aliases and produce an informational diagnostic that the canonical spelling is
`[keys.editor.normal...]`. The legacy `codegg.jsonc` `keybinds` object remains a supported
global overlay during migration. Terminal PTY/shell/sandbox key forwarding is untouched.

**D2 — Shared parser and frontend resolver.** `codegg-config` owns parsing, layering and the
neutral model (`KeymapFocus`, scoped mode menus, flattened binding leaves). Each frontend
compiles that model against its action catalog into one resolver keyed by `(focus, mode)`.
The TUI resolver validates stable action names, parses key sequences up to the existing bound,
reports unknown actions/focuses/modes/bad keys and duplicate-key conflicts through
`problems`, and applies deterministic precedence: project layer over global layer; canonical
scoped binding over legacy alias; legacy `keybinds` lowest. Desktop consumes the same config
model and supplies its own action catalog, so it gains the wiring without a TUI dependency.

**D3 — Editor Normal-mode configuration breadth.** The editor resolver accepts direct chords
and multi-key sequences rooted at any key (not only `space`), configured via `[keys.editor.<mode>]`.
Stable editor action names include the existing snake_case `EditorCommandName` values plus
motion, selection, edit and mode verbs, and global `ActionKey` names where the editor
delegates to app actions. A configured leaf remaps the matching built-in Helix key/prefix;
unconfigured keys retain today's built-in grammar. The pending sequence rides in the existing
single `EditorPrefix` state machine as one additional `Keymap` variant (guard contract updated
deliberately). Shipped defaults still bind `space q a` to `llm_insert`.

**D4 — VIM profile as a separate motion layer.** The persisted boolean `vim_mode` selects the
profile globally (false = Helix default, true = VIM). In VIM mode the editor dispatches
Normal/Visual mode through a separate VIM grammar module with VIM semantics (cursor model,
counts, operators, text objects, registers, undo/redo, search, ex commands, insert entry),
leaving the Helix dispatch path unchanged when the profile is off. The TUI global binding map
and help select VIM alternatives in VIM mode. Configured `[keys.editor.normal]` leaves apply
in both profiles by stable action intent; VIM-specific grammar keys remain available unless
remapped.

**D5 — Switching commands and persistence.** `/vim` in the composer, `:vim` in the editor,
`/helix` plus `/hx`, and `:helix` plus `:hx` switch the global profile immediately in the
running frontend and persist `vim_mode` through the existing configuration write authority to
the global config layer. The switch updates bound keymaps, editor dispatch, help and panel
contexts atomically; failure to persist is surfaced without silently reverting the immediate
switch. No daemon protocol or storage change is required.

**D6 — Generated help.** Help rows are derived from the active resolver's resolved bindings
plus the action catalog's labels/conditions, for global, composer and editor scopes; static
rows remain only for surfaces not yet catalogued (dialogs/component-local keys). Configured
rebindings and the active VIM profile are reflected without a restart.

## Consequences

### Positive

- One file and one resolver define configurable bindings across surfaces and frontends.
- Conflict/unknown diagnostics replace silently unwired config entries.
- Helix and VIM layers remain independently testable; switching is durable.

### Negative

- `EditorConfigFile` and `EditorKeymap`/resolver APIs grow; internal callers migrate.
- VIM grammar is substantial new editor surface with its own test matrix.
- Legacy aliases and `keybinds` require continued compatibility tests.

### Neutral or deferred

- Desktop UI binding application uses the shared parser/resolver wiring but desktop widget
  adoption is deferred.
- `g`/`z`/`m`/register built-in Helix grammars can be exposed as configured tables in a
  later milestone; this line supports user-defined sequences without replacing them.

## Compatibility and migration

- Existing `editor.toml` files with `[keys.normal.space.q]` continue to load identically.
- Existing `codegg.jsonc` `keybinds` continue to resolve as before, then accept canonical
  overrides on top.
- `vim_mode` keeps its existing key name and boolean shape.
- Invalid or conflicting config entries never panic; the previous/default binding remains
  and a diagnostic is surfaced.

## Security and reliability implications

No authorization, storage, protocol or shell-forwarding change. Config writes use the
existing config-write authority and validate before replace. Help/diagnostics render
plain text only.

## Source verification

**2026-12-20** — read against `crates/codegg-config/src/{editor,paths,config_write}.rs`, `crates/codegg-tui/assets/editor.toml`, `crates/codegg-tui/src/{editor_keymap,input,editor}.rs`, `crates/codegg-tui/src/commands/editor.rs`, `crates/codegg-tui/src/components/dialogs/help.rs`, `crates/codegg-tui/src/app/mod.rs`, `crates/codegg-core/src/command_catalog.rs`, and the keymap guards under `scripts/check_tui_*`.
